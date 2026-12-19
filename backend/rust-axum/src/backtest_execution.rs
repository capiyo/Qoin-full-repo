//! Provider-neutral entry point for historical execution simulation.
//!
//! The current implementation delegates to the established replay engine so
//! provider adapters share one execution boundary and preserve its causal fill
//! ordering. Provider-specific contract, margin, and session models are not yet
//! represented by this boundary; callers must continue to record their assumptions.
pub(crate) use crate::backtest::{ReplayEvent, ReplayResult};

pub(crate) fn replay_with_state_paced_decisions(
    events: Vec<ReplayEvent>,
    decisions: &[crate::state_paced_backtest::StatePacedBacktestDecision],
    model_version: &str,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
) -> Result<ReplayResult, String> {
    crate::backtest::replay_with_state_paced_decisions(
        events, decisions, model_version, initial_capital, fee_bps, slippage_bps,
        latency_ms, max_participation_rate, market_impact_bps,
    )
}

pub(crate) fn replay_with_state_paced_decisions_with_policy(
    events: Vec<ReplayEvent>,
    decisions: &[crate::state_paced_backtest::StatePacedBacktestDecision],
    model_version: &str,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
    allow_short: bool,
) -> Result<ReplayResult, String> {
    crate::backtest::replay_with_state_paced_decisions_with_policy(
        events, decisions, model_version, initial_capital, fee_bps, slippage_bps,
        latency_ms, max_participation_rate, market_impact_bps, allow_short,
    )
}

pub(crate) fn replay_with_coinm_inverse_state_paced_decisions(
    events: Vec<ReplayEvent>,
    decisions: &[crate::state_paced_backtest::StatePacedBacktestDecision],
    model_version: &str,
    initial_capital_settlement_coin: f64,
    contract_size_quote: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
    quantity_step_contracts: f64,
) -> Result<ReplayResult, String> {
    crate::backtest::replay_with_coinm_inverse_state_paced_decisions(
        events, decisions, model_version, initial_capital_settlement_coin,
        contract_size_quote, fee_bps, slippage_bps, latency_ms,
        max_participation_rate, market_impact_bps, quantity_step_contracts,
    )
}

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use crate::broker_contract::{AssetClass, InstrumentSpec, OrderSide, QuantityUnit};

#[derive(Debug,Clone,Copy,Serialize,Deserialize,PartialEq,Eq)]
#[serde(rename_all="snake_case")]
pub enum ExecutionContractModel { Forex, Equity, Spot, Linear, Inverse }

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all="snake_case")]
pub enum RemainderPolicy { Carry, Cancel }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionAssumptions {
 pub maker_fee_bps:Decimal,pub taker_fee_bps:Decimal,pub spread_bps:Decimal,
 pub slippage_bps:Decimal,pub latency_ms:i64,pub max_participation:Decimal,
 pub leverage:Decimal,pub maintenance_margin_rate:Decimal,
 pub stop_out_equity_to_margin:Decimal,pub contract_model:ExecutionContractModel,pub remainder_policy:RemainderPolicy,
 pub allow_fractional_equity_shares:bool,pub account_currency:String,pub calendar_id:String,
}
impl ExecutionAssumptions {
 pub fn validate(&self)->Result<(),String>{
  if self.maker_fee_bps<Decimal::ZERO||self.taker_fee_bps<Decimal::ZERO
   ||self.spread_bps<Decimal::ZERO||self.slippage_bps<Decimal::ZERO||self.latency_ms<0
   ||self.max_participation<=Decimal::ZERO||self.max_participation>Decimal::ONE
   ||self.leverage<Decimal::ONE||self.maintenance_margin_rate<Decimal::ZERO
   ||self.maintenance_margin_rate>=Decimal::ONE||self.stop_out_equity_to_margin<Decimal::ZERO
   ||self.account_currency.trim().is_empty()||self.calendar_id.trim().is_empty(){
   return Err("invalid execution fees, limits, margin or account/calendar identity".into())
  } Ok(())
 }
}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct ExecutionWindow{pub ts_ms:i64,pub open:Decimal,pub volume:Decimal,pub session_open:bool}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct ExecutionIntent{pub decision_id:String,pub decision_ts_ms:i64,pub side:OrderSide,pub quantity:Decimal}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct SimulatedFill{pub decision_id:String,pub ts_ms:i64,pub side:OrderSide,pub quantity:Decimal,pub price:Decimal,pub fee:Decimal,pub slippage_cost:Decimal,pub notional_account:Decimal}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct ExecutionSimulationSummary{
 pub fills:Vec<SimulatedFill>,pub cancelled_quantity:Decimal,pub remaining_quantity:Decimal,
 pub fees_paid:Decimal,pub slippage_paid:Decimal,pub turnover_account:Decimal,
 pub ending_equity:Decimal,pub peak_margin_used:Decimal,pub stopped_out:bool,
 pub assumptions:ExecutionAssumptions,
}
struct Pending{intent:ExecutionIntent,remaining:Decimal}


fn validate_backtest_instrument(instrument:&InstrumentSpec,assumptions:&ExecutionAssumptions)->Result<(),String>{
 if instrument.instrument_id.trim().is_empty()||instrument.broker_id.trim().is_empty()||instrument.venue_id.trim().is_empty()
  ||instrument.broker_symbol.trim().is_empty()||instrument.quote_currency.trim().is_empty()||instrument.settlement_currency.trim().is_empty()
  ||instrument.tick_size<=Decimal::ZERO||instrument.quantity_step<=Decimal::ZERO||instrument.minimum_quantity<=Decimal::ZERO
  ||instrument.contract_multiplier<=Decimal::ZERO||instrument.price_currency_to_account_rate<=Decimal::ZERO
  ||instrument.conversion_rate_observed_at_ms<=0||instrument.minimum_notional.is_some_and(|v|v<Decimal::ZERO){
  return Err("backtest instrument identity, currency conversion, tick, lot or contract terms are invalid".into())
 }
 let compatible=match assumptions.contract_model{
  ExecutionContractModel::Forex=>instrument.asset_class==AssetClass::Forex,
  ExecutionContractModel::Equity=>matches!(instrument.asset_class,AssetClass::Equity|AssetClass::Etf),
  ExecutionContractModel::Spot=>instrument.asset_class==AssetClass::Crypto,
  ExecutionContractModel::Linear|ExecutionContractModel::Inverse=>instrument.asset_class==AssetClass::Derivative,
 };
 if !compatible{return Err("execution contract model does not match canonical instrument asset class".into())}
 if assumptions.contract_model==ExecutionContractModel::Inverse&&instrument.settlement_currency!=assumptions.account_currency{
  return Err("inverse contract account currency must match its settlement currency".into())
 }
 Ok(())
}
/// Deterministic provider-neutral simulator. Every fill is priced from a window
/// strictly later than its decision; closed sessions cannot generate fills.
pub fn simulate_provider_execution(instrument:&InstrumentSpec,assumptions:ExecutionAssumptions,
 initial_equity:Decimal,intents:&[ExecutionIntent],windows:&[ExecutionWindow])
 ->Result<ExecutionSimulationSummary,String>{
 assumptions.validate()?;
 validate_backtest_instrument(instrument,&assumptions)?;
 if initial_equity<=Decimal::ZERO||instrument.tick_size<=Decimal::ZERO
  ||instrument.quantity_step<=Decimal::ZERO||instrument.contract_multiplier<=Decimal::ZERO
  ||instrument.price_currency_to_account_rate<=Decimal::ZERO{return Err("invalid capital or instrument execution terms".into())}
 let mut ws=windows.to_vec();ws.sort_by_key(|w|w.ts_ms);
 if ws.windows(2).any(|p|p[0].ts_ms>=p[1].ts_ms)||ws.iter().any(|w|w.ts_ms<=0||w.open<=Decimal::ZERO||w.volume<Decimal::ZERO){
  return Err("execution windows must have unique increasing times and positive prices/non-negative volume".into())
 }
 let mut pending=intents.iter().cloned().map(|i|{
  if i.decision_id.trim().is_empty()||i.decision_ts_ms<=0||i.quantity<=Decimal::ZERO{return Err("invalid execution intent".to_owned())}
  if instrument.asset_class==AssetClass::Equity&&instrument.quantity_unit==QuantityUnit::Shares
   &&!assumptions.allow_fractional_equity_shares&&i.quantity.fract()!=Decimal::ZERO{
   return Err("fractional equity shares are disabled".to_owned())
  }
  Ok(Pending{remaining:i.quantity,intent:i})
 }).collect::<Result<Vec<_>,String>>()?;
 pending.sort_by_key(|p|p.intent.decision_ts_ms);
 let(mut fills,mut fees,mut slippage,mut turnover,mut equity,mut peak_margin,mut cancelled,mut stopped)=
 (Vec::new(),Decimal::ZERO,Decimal::ZERO,Decimal::ZERO,initial_equity,Decimal::ZERO,Decimal::ZERO,false);
 for w in &ws{
  if stopped{break} if !w.session_open||w.volume<=Decimal::ZERO{continue}
  let mut available=w.volume.checked_mul(assumptions.max_participation).ok_or("participation overflow")?;
  for p in pending.iter_mut().filter(|p|p.remaining>Decimal::ZERO&&p.intent.decision_ts_ms.checked_add(assumptions.latency_ms).is_some_and(|eligible|eligible<w.ts_ms)){
   if available<=Decimal::ZERO{break}
   let raw_quantity=p.remaining.min(available);
   let mut q=(raw_quantity/instrument.quantity_step).floor()*instrument.quantity_step;
   if instrument.asset_class==AssetClass::Equity&&instrument.quantity_unit==QuantityUnit::Shares&&!assumptions.allow_fractional_equity_shares{q=q.floor()}
   if q<instrument.minimum_quantity{continue}
   let cost=(assumptions.spread_bps/Decimal::from(20_000))+(assumptions.slippage_bps/Decimal::from(10_000));
   let factor=match p.intent.side{OrderSide::Buy=>Decimal::ONE+cost,OrderSide::Sell=>Decimal::ONE-cost};
   let raw_price=w.open.checked_mul(factor).ok_or("fill price overflow")?;
   let ticks=(raw_price/instrument.tick_size).floor();
   let ticks=if p.intent.side==OrderSide::Buy&&ticks*instrument.tick_size<raw_price{ticks+Decimal::ONE}else{ticks};
   let price=ticks*instrument.tick_size;
   if price<=Decimal::ZERO{return Err("execution costs produced non-positive tick-rounded fill price".into())}
   let notional=match assumptions.contract_model{
    ExecutionContractModel::Inverse=>q.checked_mul(instrument.contract_multiplier).and_then(|v|v.checked_div(price)).and_then(|v|v.checked_mul(instrument.price_currency_to_account_rate)),
    _=>q.checked_mul(instrument.contract_multiplier).and_then(|v|v.checked_mul(price)).and_then(|v|v.checked_mul(instrument.price_currency_to_account_rate)),
   }.ok_or("notional conversion overflow")?;
   if instrument.minimum_notional.is_some_and(|minimum|notional<minimum){continue}
   let fee=notional.checked_mul(assumptions.taker_fee_bps/Decimal::from(10_000)).ok_or("fee overflow")?;
   let slip=notional.checked_mul(assumptions.slippage_bps/Decimal::from(10_000)).ok_or("slippage overflow")?;
   let margin=notional.checked_div(assumptions.leverage).ok_or("margin overflow")?;
   if margin>equity{if assumptions.remainder_policy==RemainderPolicy::Cancel{cancelled+=p.remaining;p.remaining=Decimal::ZERO}continue}
   equity=equity.checked_sub(fee).ok_or("equity overflow")?;fees+=fee;slippage+=slip;turnover+=notional;
   p.remaining-=q;available-=q;peak_margin=peak_margin.max(margin);
   fills.push(SimulatedFill{decision_id:p.intent.decision_id.clone(),ts_ms:w.ts_ms,side:p.intent.side,quantity:q,price,fee,slippage_cost:slip,notional_account:notional});
   let maintenance=margin.checked_mul(assumptions.maintenance_margin_rate).ok_or("maintenance margin overflow")?;
   if equity<=maintenance.checked_mul(assumptions.stop_out_equity_to_margin).ok_or("stop-out threshold overflow")?{stopped=true;break}
  }
 }
 for p in &mut pending{if assumptions.remainder_policy==RemainderPolicy::Cancel&&p.remaining>Decimal::ZERO{cancelled+=p.remaining;p.remaining=Decimal::ZERO}}
 let remaining=pending.iter().map(|p|p.remaining).sum();
 Ok(ExecutionSimulationSummary{fills,cancelled_quantity:cancelled,remaining_quantity:remaining,fees_paid:fees,slippage_paid:slippage,turnover_account:turnover,ending_equity:equity,peak_margin_used:peak_margin,stopped_out:stopped,assumptions})
}

#[cfg(test)]
mod provider_execution_tests {
    use super::*;
    use crate::broker_contract::{AssetClass, QuantityUnit};

    fn instrument() -> InstrumentSpec {
        InstrumentSpec {
            instrument_id: "EURUSD".into(),
            broker_id: "test-provider".into(),
            venue_id: "test-venue".into(),
            broker_symbol: "EURUSD".into(),
            asset_class: AssetClass::Forex,
            base_currency: Some("EUR".into()),
            quote_currency: "USD".into(),
            settlement_currency: "USD".into(),
            quantity_unit: QuantityUnit::Units,
            contract_multiplier: Decimal::ONE,
            tick_size: Decimal::new(1, 4),
            quantity_step: Decimal::ONE,
            minimum_quantity: Decimal::ONE,
            minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE,
            conversion_rate_observed_at_ms: 1,
        }
    }

    fn assumptions(fee_bps: Decimal) -> ExecutionAssumptions {
        ExecutionAssumptions {
            maker_fee_bps: Decimal::ZERO,
            taker_fee_bps: fee_bps,
            spread_bps: Decimal::ZERO,
            slippage_bps: Decimal::ZERO,
            latency_ms: 0,
            max_participation: Decimal::ONE,
            leverage: Decimal::ONE,
            maintenance_margin_rate: Decimal::new(5, 1),
            stop_out_equity_to_margin: Decimal::ONE,
            contract_model: ExecutionContractModel::Forex,
            remainder_policy: RemainderPolicy::Carry,
            allow_fractional_equity_shares: false,
            account_currency: "USD".into(),
            calendar_id: "always_open_test".into(),
        }
    }

    #[test]
    fn stop_out_is_reported_when_post_fill_equity_reaches_maintenance_threshold() {
        let result = simulate_provider_execution(
            &instrument(),
            assumptions(Decimal::from(5_000)),
            Decimal::from(100),
            &[ExecutionIntent {
                decision_id: "decision-1".into(),
                decision_ts_ms: 1_000,
                side: OrderSide::Buy,
                quantity: Decimal::ONE,
            }],
            &[ExecutionWindow {
                ts_ms: 2_000,
                open: Decimal::from(100),
                volume: Decimal::from(10),
                session_open: true,
            }],
        ).unwrap();
        assert_eq!(result.fills.len(), 1);
        assert!(result.stopped_out);
        assert_eq!(result.ending_equity, Decimal::from(50));
        assert_eq!(result.peak_margin_used, Decimal::from(100));
    }


    #[test]
    fn latency_defers_fill_and_buy_prices_round_up_to_the_instrument_tick() {
        let mut model=assumptions(Decimal::ZERO);
        model.latency_ms=1_000;
        model.slippage_bps=Decimal::from(5);
        let result=simulate_provider_execution(&instrument(),model,Decimal::from(1_000),
            &[ExecutionIntent{decision_id:"delayed".into(),decision_ts_ms:1_000,side:OrderSide::Buy,quantity:Decimal::ONE}],
            &[
                ExecutionWindow{ts_ms:1_500,open:Decimal::from(100),volume:Decimal::from(10),session_open:true},
                ExecutionWindow{ts_ms:2_001,open:Decimal::from(100),volume:Decimal::from(10),session_open:true},
            ]).unwrap();
        assert_eq!(result.fills.len(),1);
        assert_eq!(result.fills[0].ts_ms,2_001);
        assert_eq!(result.fills[0].price,Decimal::new(10005,2));
    }

    #[test]
    fn minimum_notional_and_quantity_step_are_enforced_before_fill() {
        let mut spec=instrument();
        spec.quantity_step=Decimal::new(5,1);
        spec.minimum_quantity=Decimal::new(5,1);
        spec.minimum_notional=Some(Decimal::from(60));
        let result=simulate_provider_execution(&spec,assumptions(Decimal::ZERO),Decimal::from(1_000),
            &[ExecutionIntent{decision_id:"small".into(),decision_ts_ms:1_000,side:OrderSide::Buy,quantity:Decimal::ONE}],
            &[ExecutionWindow{ts_ms:2_000,open:Decimal::from(100),volume:Decimal::from(10),session_open:true}]).unwrap();
        assert_eq!(result.fills.len(),1);
        assert_eq!(result.fills[0].quantity,Decimal::ONE);
        assert!(result.fills[0].notional_account>=Decimal::from(60));
    }


    #[test]
    fn inverse_contract_notional_is_face_value_divided_by_price_in_settlement_coin() {
        let spec=InstrumentSpec{instrument_id:"BTCUSD_PERP".into(),broker_id:"binance_coinm".into(),venue_id:"binance_coinm".into(),
         broker_symbol:"BTCUSD_PERP".into(),asset_class:AssetClass::Derivative,base_currency:Some("BTC".into()),
         quote_currency:"USD".into(),settlement_currency:"BTC".into(),quantity_unit:QuantityUnit::Contracts,
         contract_multiplier:Decimal::from(100),tick_size:Decimal::ONE,quantity_step:Decimal::ONE,
         minimum_quantity:Decimal::ONE,minimum_notional:None,price_currency_to_account_rate:Decimal::ONE,conversion_rate_observed_at_ms:1};
        let mut model=assumptions(Decimal::ZERO);model.contract_model=ExecutionContractModel::Inverse;model.account_currency="BTC".into();
        let result=simulate_provider_execution(&spec,model,Decimal::ONE,
         &[ExecutionIntent{decision_id:"inverse-1".into(),decision_ts_ms:1_000,side:OrderSide::Buy,quantity:Decimal::ONE}],
         &[ExecutionWindow{ts_ms:2_000,open:Decimal::from(10_000),volume:Decimal::from(10),session_open:true}]).unwrap();
        assert_eq!(result.turnover_account,Decimal::new(1,2));
    }

    #[test]
    fn over_margin_order_is_not_filled() {
        let result = simulate_provider_execution(
            &instrument(),
            assumptions(Decimal::ZERO),
            Decimal::from(50),
            &[ExecutionIntent {
                decision_id: "decision-over-margin".into(),
                decision_ts_ms: 1_000,
                side: OrderSide::Buy,
                quantity: Decimal::ONE,
            }],
            &[ExecutionWindow {
                ts_ms: 2_000,
                open: Decimal::from(100),
                volume: Decimal::from(10),
                session_open: true,
            }],
        ).unwrap();
        assert!(result.fills.is_empty());
        assert!(!result.stopped_out);
        assert_eq!(result.remaining_quantity, Decimal::ONE);
    }
}
