//! Provider-ingestion adapter for hierarchical feeder measurements.
//!
//! Values are read only from the accepted, canonical SymbolState produced by
//! the provider event reducer. A missing field stays unavailable; no feeder is
//! synthesized from a mainstream variable or from a neutral default.
use crate::{adaptive_vector_hierarchy::{FeederMeasurement, HierarchicalVectorSchema}, models::{MarketEvent, SymbolState}};

#[derive(Clone, Copy)]
struct SourceValue {
    value: Option<f64>,
    observed_at_ms: Option<i64>,
    quality: f64,
}

fn source_value(source: &str, state: &SymbolState) -> Option<SourceValue> {
    let (value, timestamp) = match source {
        "symbol_state.ewma_abs_return" => (Some(state.ewma_abs_return), state.last_price_ts_ms),
        "symbol_state.spread_bps" => (state.spread_bps, state.last_book_ts_ms),
        "symbol_state.liquidity_imbalance" => (
            state.liquidity_available.then_some(state.liquidity_imbalance),
            state.last_book_ts_ms,
        ),
        "symbol_state.order_flow_imbalance" => (
            (state.trade_count > 0).then_some(state.order_flow_imbalance),
            state.last_signed_trade_ts_ms,
        ),
        "symbol_state.signed_quote_flow" => (
            (state.trade_count > 0).then_some(state.signed_quote_flow),
            state.last_signed_trade_ts_ms,
        ),
        "symbol_state.event_intensity" => (
            (state.event_count > 0).then_some(state.event_intensity),
            state.last_event_ts_ms,
        ),
        "symbol_state.funding_rate" => (state.funding_rate, state.last_funding_ts_ms),
        "symbol_state.open_interest_change" => (
            state.last_open_interest_change_ts_ms.map(|_| state.open_interest_change),
            state.last_open_interest_change_ts_ms,
        ),
        "symbol_state.liquidation_pressure" => (
            state.last_liquidation_ts_ms.map(|_| state.liquidation_pressure),
            state.last_liquidation_ts_ms,
        ),
        "symbol_state.basis_bps" => (
            state.mark_price.zip(state.last_price).and_then(|(mark, last)| {
                (last.is_finite() && last > 0.0 && mark.is_finite())
                    .then_some((mark / last - 1.0) * 10_000.0)
            }),
            state.last_price_ts_ms,
        ),
        _ => return None,
    };
    Some(SourceValue {
        value: value.filter(|v| v.is_finite()),
        observed_at_ms: timestamp,
        quality: if value.is_some() { state.state_quality.clamp(0.0, 1.0) } else { 0.0 },
    })
}

/// Build one point-in-time observation per schema feeder from provider-reduced
/// market state. Unsupported source contracts are rejected, not silently
/// populated with a similarly named or duplicated value.
pub(crate) fn measurements_from_provider_state(
    schema: &HierarchicalVectorSchema,
    event: &MarketEvent,
    state: &SymbolState,
) -> Result<Vec<FeederMeasurement>, String> {
    schema.validate()?;
    if !schema.instrument_id.eq_ignore_ascii_case(&event.symbol)
        || !schema.venue_id.eq_ignore_ascii_case(&event.venue)
        || !state.symbol.eq_ignore_ascii_case(&event.symbol)
        || !state.venue.eq_ignore_ascii_case(&event.venue)
        || state.last_event_ts_ms != Some(event.ts_ms)
    {
        return Err("provider feeder state does not match accepted event identity".into());
    }
    let mut result = Vec::new();
    for mainstream in &schema.mainstreams {
        for feeder in &mainstream.feeders {
            let source = source_value(&feeder.source, state)
                .ok_or_else(|| format!("unsupported provider feeder source contract: {}", feeder.source))?;
            let observed_at_ms = source.observed_at_ms.unwrap_or(0);
            let causal = observed_at_ms > 0 && observed_at_ms <= event.ts_ms;
            result.push(FeederMeasurement {
                key: feeder.key.clone(),
                raw_value: if causal { source.value } else { None },
                quality: if causal { source.quality } else { 0.0 },
                source: feeder.source.clone(),
                event_time_ms: if causal { observed_at_ms } else { event.ts_ms },
                available_at_ms: event.ts_ms,
            });
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adaptive_vector_hierarchy::{FeederDefinition, MainstreamDefinition, Normalization};

    fn schema(source: &str) -> HierarchicalVectorSchema {
        HierarchicalVectorSchema {
            instrument_id: "BTCUSDT".into(), venue_id: "binance_usdm".into(),
            market_type: "derivatives".into(), fingerprint: "provider-state-test-v1".into(),
            mainstreams: vec![MainstreamDefinition {
                key: "volatility".into(), label: "Volatility".into(),
                feeders: vec![FeederDefinition {
                    key: "realized_volatility".into(), label: "Realized volatility".into(),
                    source: source.into(),
                    normalization: Normalization { center: 0.0, scale: 1.0, polarity: 1.0 },
                    prior_influence: 1.0,
                }],
            }],
        }
    }

    #[test]
    fn reads_real_provider_reduced_value_and_preserves_source_time() {
        let event = MarketEvent {
            event_id: "e1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 10_000, price: Some(100.0), size: Some(1.0),
            side: Some("buy".into()), bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let state = SymbolState {
            venue: event.venue.clone(), symbol: event.symbol.clone(),
            last_event_ts_ms: Some(event.ts_ms), last_price_ts_ms: Some(9_900),
            ewma_abs_return: 0.02, state_quality: 0.8, ..SymbolState::default()
        };
        let values = measurements_from_provider_state(&schema("symbol_state.ewma_abs_return"), &event, &state).unwrap();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].raw_value, Some(0.02));
        assert_eq!(values[0].event_time_ms, 9_900);
        assert_eq!(values[0].available_at_ms, 10_000);
        assert_eq!(values[0].quality, 0.8);
    }

    #[test]
    fn unknown_sources_fail_closed_instead_of_becoming_zero() {
        let event = MarketEvent {
            event_id: "e1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 10_000, price: None, size: None, side: None,
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let state = SymbolState {
            venue: event.venue.clone(), symbol: event.symbol.clone(),
            last_event_ts_ms: Some(event.ts_ms), ..SymbolState::default()
        };
        assert!(measurements_from_provider_state(&schema("synthetic.volatility"), &event, &state).is_err());
    }

    #[test]
    fn missing_provider_field_stays_unavailable() {
        let event = MarketEvent {
            event_id: "e1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 10_000, price: None, size: None, side: None,
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let state = SymbolState {
            venue: event.venue.clone(), symbol: event.symbol.clone(),
            last_event_ts_ms: Some(event.ts_ms), ..SymbolState::default()
        };
        let values = measurements_from_provider_state(&schema("symbol_state.funding_rate"), &event, &state).unwrap();
        assert_eq!(values[0].raw_value, None);
        assert_eq!(values[0].quality, 0.0);
    }
}
