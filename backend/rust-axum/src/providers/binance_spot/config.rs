//! Binance Spot historical source request contract and bounded source settings.
use serde::Deserialize;
pub(crate) const BINANCE_SPOT_AGG_TRADES:&str="https://api.binance.com/api/v3/aggTrades";
pub(crate) const BINANCE_SPOT_FUNDING_UNAVAILABLE:&str="https://fapi.binance.com/fapi/v1/fundingRate";
pub(crate) const BINANCE_SPOT_OPEN_INTEREST_UNAVAILABLE:&str="https://fapi.binance.com/futures/data/openInterestHist";
pub(crate) const BINANCE_SPOT_MARK_PRICE_UNAVAILABLE:&str="https://fapi.binance.com/fapi/v1/markPriceKlines";
pub(crate) const OPEN_INTEREST_HISTORY_MS:i64=29*24*60*60*1_000;
pub(crate) const PAGE_LIMIT:u16=1_000;
pub(crate) const LIVE_OVERLAP_GUARD_MS:i64=5*60*1_000;
#[derive(Debug, Deserialize)]
pub(crate) struct BinanceSpotStatePacedBacktestRequest {
    pub symbol: String,
    pub from_ms: i64,
    pub to_ms: i64,
    pub max_events: Option<i64>,
    pub window_minutes: Option<u32>,
    pub initial_capital: Option<f64>,
    pub fee_bps: Option<f64>,
    pub slippage_bps: Option<f64>,
    pub latency_ms: Option<i64>,
    pub max_participation_rate: Option<f64>,
    pub market_impact_bps: Option<f64>,
    pub account_id: Option<String>,
    pub account_cost_overrides: Option<crate::providers::cost_schedule::ProviderCostOverrides>,
}
