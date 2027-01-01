//! Provider-neutral entry point for historical execution simulation.
//!
//! The current implementation delegates to the established replay engine so
//! provider adapters share one execution boundary and preserve its causal fill
//! ordering. Provider-specific contract, margin, and session models are not yet
//! represented by this boundary; callers must continue to record their assumptions.
use crate::backtest::ReplayPendingOrder;
pub(crate) use crate::backtest::{ReplayEvent, ReplayResult};

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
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

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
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

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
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
 pub allow_fractional_equity_shares:bool,#[serde(default)]pub allow_short:bool,pub account_currency:String,pub calendar_id:String,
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
pub struct ExecutionWindow{pub ts_ms:i64,pub open:Decimal,pub close:Decimal,pub volume:Decimal,pub session_open:bool}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct ExecutionIntent{pub decision_id:String,pub decision_ts_ms:i64,pub side:OrderSide,pub quantity:Decimal}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct SimulatedFill{
 pub decision_id:String,pub ts_ms:i64,pub side:OrderSide,pub quantity:Decimal,pub price:Decimal,
 pub fee:Decimal,pub slippage_cost:Decimal,pub notional_account:Decimal,
 #[serde(default)]pub realized_pnl:Decimal,#[serde(default)]pub forced_liquidation:bool,
}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct ExecutionEquityPoint {
 pub ts_ms:i64,pub equity:Decimal,pub mark_price:Decimal,pub exposure_pct:Decimal,
}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct ExecutionSimulationSummary{
 pub fills:Vec<SimulatedFill>,pub equity_curve:Vec<ExecutionEquityPoint>,pub cancelled_quantity:Decimal,pub remaining_quantity:Decimal,
 pub fees_paid:Decimal,pub slippage_paid:Decimal,pub turnover_account:Decimal,
 pub net_funding_cashflow:Decimal,pub funding_settlements:usize,pub funding_settlements_skipped_missing_mark:usize,
 pub realized_pnl:Decimal,pub unrealized_pnl:Decimal,pub open_position_quantity:Decimal,
 pub open_position_notional:Decimal,pub ending_equity:Decimal,pub peak_margin_used:Decimal,
 pub stopped_out:bool,pub assumptions:ExecutionAssumptions,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FundingEvent {
    pub instrument_id: String,
    pub ts_ms: i64,
    /// Positive rates debit longs and credit shorts; negative rates do the reverse.
    pub funding_rate: Decimal,
    /// Provider mark price observed at the funding timestamp.
    pub mark_price: Option<Decimal>,
}
struct Pending{intent:ExecutionIntent,remaining:Decimal}

#[allow(clippy::too_many_arguments)]
fn apply_funding_settlement(
    instrument: &InstrumentSpec,
    model: ExecutionContractModel,
    position: Decimal,
    event: &FundingEvent,
    cash: &mut Decimal,
    net_funding_cashflow: &mut Decimal,
    settlements: &mut usize,
    skipped_missing_mark: &mut usize,
) -> Result<(), String> {
    if position == Decimal::ZERO { return Ok(()); }
    let Some(mark_price) = event.mark_price.filter(|price| *price > Decimal::ZERO) else {
        *skipped_missing_mark += 1;
        return Ok(());
    };
    let notional = execution_notional(instrument, model, position.abs(), mark_price)?;
    let signed_notional = if position > Decimal::ZERO { notional } else { -notional };
    let cashflow = signed_notional.checked_mul(-event.funding_rate)
        .ok_or("funding cashflow arithmetic overflow")?;
    *cash = cash.checked_add(cashflow).ok_or("funding cashflow account balance overflow")?;
    *net_funding_cashflow = net_funding_cashflow.checked_add(cashflow)
        .ok_or("net funding cashflow overflow")?;
    *settlements += 1;
    Ok(())
}

fn validate_backtest_instrument(
    instrument: &InstrumentSpec,
    assumptions: &ExecutionAssumptions,
) -> Result<(), String> {
    instrument.validate().map_err(|error| format!("invalid execution instrument: {error}"))?;
    let compatible = match assumptions.contract_model {
        ExecutionContractModel::Forex => instrument.asset_class == AssetClass::Forex,
        ExecutionContractModel::Equity => matches!(instrument.asset_class, AssetClass::Equity | AssetClass::Etf),
        ExecutionContractModel::Spot => instrument.asset_class == AssetClass::Crypto
            && instrument.derivative_definition.is_none(),
        ExecutionContractModel::Linear => instrument.asset_class == AssetClass::Derivative
            && instrument.derivative_definition.as_ref().is_some_and(|terms|
                !terms.inverse && terms.market_class != crate::market_instrument::MarketClass::Option),
        ExecutionContractModel::Inverse => instrument.asset_class == AssetClass::Derivative
            && instrument.derivative_definition.as_ref().is_some_and(|terms|
                terms.inverse && terms.market_class != crate::market_instrument::MarketClass::Option)
    };
    if !compatible {
        return Err("execution contract model does not match the canonical instrument and derivative contract terms".into());
    }
    if instrument.asset_class == AssetClass::Derivative {
        let terms = instrument.derivative_definition.as_ref()
            .ok_or_else(|| "derivative backtest requires canonical contract terms".to_owned())?;
        if terms.market_class == crate::market_instrument::MarketClass::Option {
            return Err("option backtesting requires premium, underlying and expiry-payoff event streams; generic linear/inverse futures simulation is not valid for options".into());
        }
    }
    if instrument.settlement_currency != assumptions.account_currency {
        return Err("execution settlement currency must match the simulator account currency unless an observed conversion is supplied".into());
    }
    Ok(())
}

fn execution_notional(instrument:&InstrumentSpec,model:ExecutionContractModel,quantity:Decimal,price:Decimal)->Result<Decimal,String>{
 let native=match model{
  ExecutionContractModel::Inverse=>{
   let face_value=instrument.derivative_definition.as_ref().and_then(|terms|terms.contract_value)
    .unwrap_or(instrument.contract_multiplier);
   quantity.checked_mul(face_value).and_then(|v|v.checked_div(price))
  },
  _=>quantity.checked_mul(instrument.contract_multiplier).and_then(|v|v.checked_mul(price)),
 }.ok_or("execution notional overflow")?;
 native.checked_mul(instrument.price_currency_to_account_rate).ok_or("account-currency notional conversion overflow".into())
}
fn execution_pnl(instrument:&InstrumentSpec,model:ExecutionContractModel,quantity:Decimal,entry:Decimal,exit:Decimal,long:bool)->Result<Decimal,String>{
 let native=match model{
  ExecutionContractModel::Inverse=>{
   let inverse_entry=Decimal::ONE.checked_div(entry).ok_or("inverse entry price division failed")?;
   let inverse_exit=Decimal::ONE.checked_div(exit).ok_or("inverse exit price division failed")?;
   let move_value=if long{inverse_entry-inverse_exit}else{inverse_exit-inverse_entry};
   let face_value=instrument.derivative_definition.as_ref().and_then(|terms|terms.contract_value)
    .unwrap_or(instrument.contract_multiplier);
   quantity.checked_mul(face_value).and_then(|v|v.checked_mul(move_value))
  },
  _=>{
   let move_value=if long{exit-entry}else{entry-exit};
   quantity.checked_mul(instrument.derivative_definition.as_ref().and_then(|terms|terms.contract_value)
    .unwrap_or(instrument.contract_multiplier)).and_then(|v|v.checked_mul(move_value))
  }
 }.ok_or("realized PnL arithmetic overflow")?;
 native.checked_mul(instrument.price_currency_to_account_rate).ok_or("realized PnL account conversion overflow".into())
}
fn margin_for_position(instrument:&InstrumentSpec,model:ExecutionContractModel,quantity:Decimal,price:Decimal,leverage:Decimal)->Result<Decimal,String>{
 if quantity==Decimal::ZERO{return Ok(Decimal::ZERO)}
 execution_notional(instrument,model,quantity.abs(),price)?.checked_div(leverage).ok_or("position margin division failed".into())
}

/// Provider-neutral net-position simulator. Fills occur only after configured
/// latency; equity is marked at every completed window close. Opposite-side
/// fills reduce/close the net position, realize PnL, and may reverse exposure.
/// A maintenance breach forces a simulated close and permanently stops the run.
pub fn simulate_provider_execution(instrument:&InstrumentSpec,assumptions:ExecutionAssumptions,
 initial_equity:Decimal,intents:&[ExecutionIntent],windows:&[ExecutionWindow])
 ->Result<ExecutionSimulationSummary,String>{
    simulate_provider_execution_with_funding(instrument, assumptions, initial_equity, intents, windows, &[])
}

pub fn simulate_provider_execution_with_funding(
 instrument:&InstrumentSpec,assumptions:ExecutionAssumptions,
 initial_equity:Decimal,intents:&[ExecutionIntent],windows:&[ExecutionWindow],funding_events:&[FundingEvent])
 ->Result<ExecutionSimulationSummary,String>{
 assumptions.validate()?;
 validate_backtest_instrument(instrument,&assumptions)?;
 if !funding_events.is_empty() {
    let terms = instrument.derivative_definition.as_ref()
        .ok_or("funding events require canonical perpetual derivative terms")?;
    if terms.market_class != crate::market_instrument::MarketClass::PerpetualSwap {
        return Err("funding settlements are supported only for perpetual swap contracts".into());
    }
    terms.funding_interval_ms.ok_or("perpetual contract is missing its funding interval")?;
    let mut previous_ts = 0_i64;
    for event in funding_events {
        if event.instrument_id != instrument.instrument_id || event.ts_ms <= 0
            || event.funding_rate <= Decimal::from(-1) || event.funding_rate >= Decimal::ONE
            || event.mark_price.is_some_and(|price| price <= Decimal::ZERO)
            || (previous_ts > 0 && event.ts_ms <= previous_ts) {
            return Err("funding events must match the perpetual instrument and contain strictly increasing timestamps, valid rates and marks".into());
        }
        previous_ts = event.ts_ms;
    }
 }
 if initial_equity<=Decimal::ZERO{return Err("initial equity must be positive".into())}
 let mut ws=windows.to_vec();ws.sort_by_key(|w|w.ts_ms);
 if let Some(expiry) = instrument.derivative_definition.as_ref().and_then(|terms| terms.expiry_ts_ms) {
  if ws.last().is_some_and(|window| window.ts_ms >= expiry) {
   return Err("dated derivative backtest cannot cross expiry until provider-native expiry and settlement events are supplied".into());
  }
 }
 if ws.windows(2).any(|p|p[0].ts_ms>=p[1].ts_ms)||ws.iter().any(|w|w.ts_ms<=0||w.open<=Decimal::ZERO||w.close<=Decimal::ZERO||w.volume<Decimal::ZERO){
  return Err("execution windows must have unique increasing timestamps and positive open/close prices and non-negative volume".into())
 }
 let mut pending=intents.iter().cloned().map(|intent|{
  if intent.decision_id.trim().is_empty()||intent.decision_ts_ms<=0||intent.quantity<=Decimal::ZERO{return Err("invalid execution intent".to_owned())}
  if instrument.asset_class==AssetClass::Equity&&instrument.quantity_unit==QuantityUnit::Shares&&!assumptions.allow_fractional_equity_shares&&intent.quantity.fract()!=Decimal::ZERO{
   return Err("fractional equity shares are disabled for this instrument".to_owned())
  }
  Ok(Pending{remaining:intent.quantity,intent})
 }).collect::<Result<Vec<_>,String>>()?;
 pending.sort_by_key(|item|item.intent.decision_ts_ms);
 let(mut fills,mut fees,mut slippage,mut turnover,mut cash,mut realized,mut peak_margin,mut cancelled,mut stopped)=
 (Vec::new(),Decimal::ZERO,Decimal::ZERO,Decimal::ZERO,initial_equity,Decimal::ZERO,Decimal::ZERO,Decimal::ZERO,false);
 let(mut net_funding_cashflow,mut funding_settlements,mut funding_skipped_missing_mark)=(Decimal::ZERO,0usize,0usize);
 let mut funding_index=0usize;
 let mut position=Decimal::ZERO;
 let mut average_entry=Decimal::ZERO;
 let mut equity_curve=Vec::with_capacity(ws.len());
 for window in &ws{
  if stopped{break}
  while funding_index < funding_events.len() && funding_events[funding_index].ts_ms <= window.ts_ms {
   apply_funding_settlement(instrument,assumptions.contract_model,position,&funding_events[funding_index],
    &mut cash,&mut net_funding_cashflow,&mut funding_settlements,&mut funding_skipped_missing_mark)?;
   funding_index+=1;
  }
  if !window.session_open||window.volume<=Decimal::ZERO{continue}
  let mut available=window.volume.checked_mul(assumptions.max_participation).ok_or("participation capacity overflow")?;
  for item in pending.iter_mut().filter(|item|item.remaining>Decimal::ZERO&&item.intent.decision_ts_ms.checked_add(assumptions.latency_ms).is_some_and(|eligible|eligible<window.ts_ms)){
   if available<=Decimal::ZERO{break}
   if !assumptions.allow_short && item.intent.side==OrderSide::Sell && position<=Decimal::ZERO {
    if assumptions.remainder_policy==RemainderPolicy::Cancel {
     cancelled+=item.remaining;item.remaining=Decimal::ZERO;
    }
    continue;
   }
   let raw=item.remaining.min(available);
   let mut quantity=(raw/instrument.quantity_step).floor()*instrument.quantity_step;
   if instrument.asset_class==AssetClass::Equity&&instrument.quantity_unit==QuantityUnit::Shares&&!assumptions.allow_fractional_equity_shares{quantity=quantity.floor()}
   if !assumptions.allow_short && item.intent.side==OrderSide::Sell {
    quantity=(quantity.min(position)/instrument.quantity_step).floor()*instrument.quantity_step;
   }
   if quantity<instrument.minimum_quantity{continue}
   let cost=assumptions.spread_bps/Decimal::from(20_000)+assumptions.slippage_bps/Decimal::from(10_000);
   let factor=match item.intent.side{OrderSide::Buy=>Decimal::ONE+cost,OrderSide::Sell=>Decimal::ONE-cost};
   let raw_price=window.open.checked_mul(factor).ok_or("fill price overflow")?;
   let ticks=(raw_price/instrument.tick_size).floor();
   let ticks=if item.intent.side==OrderSide::Buy&&ticks*instrument.tick_size<raw_price{ticks+Decimal::ONE}else{ticks};
   let price=ticks*instrument.tick_size;
   if price<=Decimal::ZERO{return Err("costs produce non-positive tick-rounded fill price".into())}
   let notional=execution_notional(instrument,assumptions.contract_model,quantity,price)?;
   if instrument.minimum_notional.is_some_and(|minimum|notional<minimum){continue}
   let fee=notional.checked_mul(assumptions.taker_fee_bps/Decimal::from(10_000)).ok_or("fee arithmetic overflow")?;
   let slip=notional.checked_mul(assumptions.slippage_bps/Decimal::from(10_000)).ok_or("slippage arithmetic overflow")?;
   let signed=match item.intent.side{OrderSide::Buy=>quantity,OrderSide::Sell=>-quantity};
   let next_position=position+signed;
   let next_margin=margin_for_position(instrument,assumptions.contract_model,next_position,price,assumptions.leverage)?;
   let mark_unrealized=if position==Decimal::ZERO{Decimal::ZERO}else{execution_pnl(instrument,assumptions.contract_model,position.abs(),average_entry,price,position>Decimal::ZERO)?};
   if next_margin>cash+mark_unrealized{
    if assumptions.remainder_policy==RemainderPolicy::Cancel{cancelled+=item.remaining;item.remaining=Decimal::ZERO}
    continue
   }
   let mut realized_fill=Decimal::ZERO;
   if position==Decimal::ZERO||(position>Decimal::ZERO)==(signed>Decimal::ZERO){
    average_entry=if position==Decimal::ZERO{price}else{
     (average_entry*position.abs()+price*quantity)/(position.abs()+quantity)
    };
   }else{
    let closed=position.abs().min(quantity);
    realized_fill=execution_pnl(instrument,assumptions.contract_model,closed,average_entry,price,position>Decimal::ZERO)?;
    cash+=realized_fill;
    if quantity<position.abs(){/* partially reduced: preserve average entry */}
    else if quantity==position.abs(){average_entry=Decimal::ZERO}
    else{average_entry=price}
   }
   position=next_position;
   cash-=fee;fees+=fee;slippage+=slip;turnover+=notional;realized+=realized_fill;
   item.remaining-=quantity;available-=quantity;peak_margin=peak_margin.max(next_margin);
   fills.push(SimulatedFill{decision_id:item.intent.decision_id.clone(),ts_ms:window.ts_ms,side:item.intent.side,
    quantity,price,fee,slippage_cost:slip,notional_account:notional,realized_pnl:realized_fill,forced_liquidation:false});
  }
  let unrealized=if position==Decimal::ZERO{Decimal::ZERO}else{execution_pnl(instrument,assumptions.contract_model,position.abs(),average_entry,window.close,position>Decimal::ZERO)?};
  let margin=margin_for_position(instrument,assumptions.contract_model,position,window.close,assumptions.leverage)?;
  peak_margin=peak_margin.max(margin);
  let equity_mark=cash+unrealized;
  let maintenance=margin.checked_mul(assumptions.maintenance_margin_rate).ok_or("maintenance margin overflow")?;
  if position!=Decimal::ZERO&&equity_mark<=maintenance.checked_mul(assumptions.stop_out_equity_to_margin).ok_or("stop-out threshold overflow")?{
   let close_quantity=position.abs();
   let liquidation_cost=assumptions.spread_bps/Decimal::from(20_000)+assumptions.slippage_bps/Decimal::from(10_000);
   let liquidation_side=if position>Decimal::ZERO{OrderSide::Sell}else{OrderSide::Buy};
   let liquidation_factor=match liquidation_side{OrderSide::Buy=>Decimal::ONE+liquidation_cost,OrderSide::Sell=>Decimal::ONE-liquidation_cost};
   let raw_liquidation_price=window.close.checked_mul(liquidation_factor).ok_or("liquidation price overflow")?;
   let liquidation_ticks=(raw_liquidation_price/instrument.tick_size).floor();
   let liquidation_ticks=if liquidation_side==OrderSide::Buy&&liquidation_ticks*instrument.tick_size<raw_liquidation_price{liquidation_ticks+Decimal::ONE}else{liquidation_ticks};
   let liquidation_price=liquidation_ticks*instrument.tick_size;
   if liquidation_price<=Decimal::ZERO{return Err("stop-out costs produce a non-positive liquidation price".into())}
   let close_notional=execution_notional(instrument,assumptions.contract_model,close_quantity,liquidation_price)?;
   let close_fee=close_notional.checked_mul(assumptions.taker_fee_bps/Decimal::from(10_000)).ok_or("liquidation fee overflow")?;
   let close_slippage=close_notional.checked_mul(assumptions.slippage_bps/Decimal::from(10_000)).ok_or("liquidation slippage overflow")?;
   let close_pnl=execution_pnl(instrument,assumptions.contract_model,close_quantity,average_entry,liquidation_price,position>Decimal::ZERO)?;
   cash+=close_pnl-close_fee;realized+=close_pnl;fees+=close_fee;slippage+=close_slippage;turnover+=close_notional;
   fills.push(SimulatedFill{decision_id:"system_stop_out".into(),ts_ms:window.ts_ms,side:liquidation_side,quantity:close_quantity,
    price:liquidation_price,fee:close_fee,slippage_cost:close_slippage,notional_account:close_notional,
    realized_pnl:close_pnl,forced_liquidation:true});
   position=Decimal::ZERO;average_entry=Decimal::ZERO;stopped=true;
  }
  let window_unrealized=if position==Decimal::ZERO{Decimal::ZERO}else{
   execution_pnl(instrument,assumptions.contract_model,position.abs(),average_entry,window.close,position>Decimal::ZERO)?
  };
  let window_equity=cash+window_unrealized;
  let window_notional=if position==Decimal::ZERO{Decimal::ZERO}else{
   execution_notional(instrument,assumptions.contract_model,position.abs(),window.close)?
  };
  let exposure_pct=if window_equity>Decimal::ZERO{
   window_notional.checked_div(window_equity).unwrap_or(Decimal::ZERO)*Decimal::from(100)
  }else{Decimal::ZERO};
  equity_curve.push(ExecutionEquityPoint{
   ts_ms:window.ts_ms,equity:window_equity,mark_price:window.close,exposure_pct,
  });
 }
 while funding_index < funding_events.len() {
  apply_funding_settlement(instrument,assumptions.contract_model,position,&funding_events[funding_index],
   &mut cash,&mut net_funding_cashflow,&mut funding_settlements,&mut funding_skipped_missing_mark)?;
  funding_index+=1;
 }
 for item in &mut pending{if assumptions.remainder_policy==RemainderPolicy::Cancel&&item.remaining>Decimal::ZERO{cancelled+=item.remaining;item.remaining=Decimal::ZERO}}
 let remaining=pending.iter().map(|item|item.remaining).sum();
 let final_price=ws.iter().rev().find(|window|window.session_open).map(|window|window.close).unwrap_or(Decimal::ZERO);
 let unrealized=if position==Decimal::ZERO||final_price<=Decimal::ZERO{Decimal::ZERO}else{execution_pnl(instrument,assumptions.contract_model,position.abs(),average_entry,final_price,position>Decimal::ZERO)?};
 let open_notional=if position==Decimal::ZERO{Decimal::ZERO}else{execution_notional(instrument,assumptions.contract_model,position.abs(),final_price)?};
 Ok(ExecutionSimulationSummary{fills,equity_curve,cancelled_quantity:cancelled,remaining_quantity:remaining,fees_paid:fees,
  slippage_paid:slippage,turnover_account:turnover,net_funding_cashflow,funding_settlements,
  funding_settlements_skipped_missing_mark:funding_skipped_missing_mark,realized_pnl:realized,unrealized_pnl:unrealized,
  open_position_quantity:position,open_position_notional:open_notional,ending_equity:cash+unrealized,
  peak_margin_used:peak_margin,stopped_out:stopped,assumptions})
}

/// Execute state-paced decisions exclusively through the shared Decimal
/// provider model and adapt its result to the established replay response schema.
#[allow(clippy::too_many_arguments)]
pub(crate) fn replay_with_decimal_provider_execution(
    events: Vec<ReplayEvent>,
    decisions: &[crate::state_paced_backtest::StatePacedBacktestDecision],
    model_version: &str,
    instrument: &InstrumentSpec,
    assumptions: ExecutionAssumptions,
    initial_equity: Decimal,
    allow_short: bool,
    session_open: impl Fn(i64) -> bool,
) -> Result<ReplayResult, String> {
    replay_with_decimal_provider_execution_with_funding_assumption(
        events, decisions, model_version, instrument, assumptions, initial_equity,
        allow_short, session_open, None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn replay_with_decimal_provider_execution_with_funding_assumption(
    events: Vec<ReplayEvent>,
    decisions: &[crate::state_paced_backtest::StatePacedBacktestDecision],
    model_version: &str,
    instrument: &InstrumentSpec,
    assumptions: ExecutionAssumptions,
    initial_equity: Decimal,
    allow_short: bool,
    session_open: impl Fn(i64) -> bool,
    funding_bps_per_interval: Option<f64>,
) -> Result<ReplayResult, String> {
    use crate::backtest::{ReplayDecision, ReplayEquityPoint, ReplayEventCoverage, ReplayFill, ReplayOrderStatus};
    use std::collections::{BTreeMap, HashMap};
    if events.is_empty() { return Err("provider Decimal replay requires captured market events".into()); }
    let mut ordered = events;
    ordered.sort_by(|a,b| a.ts_ms.cmp(&b.ts_ms).then_with(|| a.event_id.cmp(&b.event_id)));
    let event_by_key: HashMap<(i64,String), &ReplayEvent> = ordered.iter()
        .map(|event| ((event.ts_ms,event.event_id.clone()),event)).collect();
    if decisions.windows(2).any(|pair| pair[1].decision_at_ms <= pair[0].decision_at_ms) {
        return Err("state-paced decisions must be strictly ordered by decision timestamp".into());
    }
    let mut position = Decimal::ZERO;
    let mut intents = Vec::new();
    for decision in decisions {
        let key=(decision.decision_at_ms,decision.decision_event_id.clone());
        let event=event_by_key.get(&key).ok_or("state-paced decision does not map to its exact observed source event")?;
        let price=event.price.or_else(||event.bid.zip(event.ask).map(|(bid,ask)|(bid+ask)/2.0))
            .filter(|value|value.is_finite()&&*value>0.0)
            .ok_or("state-paced decision event has no executable reference price")?;
        let price=price.to_string().parse::<Decimal>().map_err(|_|"decision price cannot be represented as Decimal")?;
        let action=decision.action.to_ascii_lowercase();
        let side=match action.as_str() {
            "buy" if position<Decimal::ZERO => Some(OrderSide::Buy),
            "buy" if position==Decimal::ZERO => Some(OrderSide::Buy),
            "sell" if position>Decimal::ZERO => Some(OrderSide::Sell),
            "sell" if allow_short && position==Decimal::ZERO => Some(OrderSide::Sell),
            "close" if position>Decimal::ZERO => Some(OrderSide::Sell),
            "close" if position<Decimal::ZERO => Some(OrderSide::Buy),
            "wait" | "buy" | "sell" | "close" => None,
            _ => return Err("state-paced engine emitted an unsupported backtest action".into()),
        };
        let Some(side)=side else { continue; };
        let quantity=if (side==OrderSide::Sell && position>Decimal::ZERO)
            || (side==OrderSide::Buy && position<Decimal::ZERO) {
            position.abs()
        } else if let Some(size)=decision.decision_size.filter(|size|size.is_finite()&&*size>0.0) {
            size.to_string().parse::<Decimal>().map_err(|_|"decision size cannot be represented as Decimal")?
        } else {
            let notional=initial_equity.checked_mul(assumptions.leverage).ok_or("position sizing notional overflow")?;
            match assumptions.contract_model {
                ExecutionContractModel::Inverse => {
                    let face_value = instrument.derivative_definition.as_ref().and_then(|terms| terms.contract_value)
                        .unwrap_or(instrument.contract_multiplier);
                    notional.checked_mul(price).and_then(|v|v.checked_div(face_value))
                },
                _ => notional.checked_div(price.checked_mul(instrument.contract_multiplier).ok_or("position sizing denominator overflow")?),
            }.ok_or("position sizing quantity overflow")?
        };
        if quantity<=Decimal::ZERO { continue; }
        intents.push(ExecutionIntent{decision_id:decision.decision_event_id.clone(),
            decision_ts_ms:decision.decision_at_ms,side,quantity});
        position+=match side {OrderSide::Buy=>quantity,OrderSide::Sell=>-quantity};
    }

    let mut grouped=BTreeMap::<i64,(Decimal,Decimal,Decimal)>::new();
    for event in &ordered {
        let Some(price)=event.price.or_else(||event.bid.zip(event.ask).map(|(bid,ask)|(bid+ask)/2.0))
            .filter(|value|value.is_finite()&&*value>0.0) else {continue};
        let price=price.to_string().parse::<Decimal>().map_err(|_|"market price cannot be represented as Decimal")?;
        let volume=event.size.or_else(||event.bid_size.zip(event.ask_size).map(|(bid,ask)|bid+ask))
            .filter(|value|value.is_finite()&&*value>=0.0).unwrap_or(0.0)
            .to_string().parse::<Decimal>().map_err(|_|"market volume cannot be represented as Decimal")?;
        grouped.entry(event.ts_ms).and_modify(|(open,close,total)|{
            let _=open;
            *close=price;*total+=volume;
        }).or_insert((price,price,volume));
    }
    let windows=grouped.into_iter().map(|(ts_ms,(open,close,volume))|ExecutionWindow{
        ts_ms,open,close,volume,session_open:session_open(ts_ms),
    }).collect::<Vec<_>>();
    let funding_interval_ms = instrument.derivative_definition.as_ref()
        .and_then(|terms| terms.funding_interval_ms).unwrap_or(0);
    let mut latest_mark: Option<(i64, Decimal)> = None;
    let mut funding_events = Vec::new();
    for event in &ordered {
        if event.event_type == "mark_price" {
            if let Some(price) = event.price.filter(|value| value.is_finite() && *value > 0.0) {
                let mark = price.to_string().parse::<Decimal>()
                    .map_err(|_| "funding mark price cannot be represented as Decimal")?;
                latest_mark = Some((event.ts_ms, mark));
            }
        }
        // Binance historical funding observations may carry both a mark price
        // and a funding rate on a mark_price event. Treat the rate as a settlement
        // observation regardless of the event's primary market-data classification.
        if event.event_type == "funding" || event.funding_rate.is_some() {
            let rate = event.funding_rate.filter(|value| value.is_finite())
                .ok_or("funding event is missing a finite provider funding rate")?;
            let funding_rate = rate.to_string().parse::<Decimal>()
                .map_err(|_| "funding rate cannot be represented as Decimal")?;
            let direct_mark = event.price.filter(|value| value.is_finite() && *value > 0.0)
                .map(|value| value.to_string().parse::<Decimal>())
                .transpose().map_err(|_| "funding event mark cannot be represented as Decimal")?;
            let mark_price = direct_mark.or_else(|| latest_mark.and_then(|(ts_ms, price)| {
                (funding_interval_ms > 0 && event.ts_ms >= ts_ms
                    && event.ts_ms.saturating_sub(ts_ms) <= funding_interval_ms).then_some(price)
            }));
            funding_events.push(FundingEvent {
                instrument_id: instrument.instrument_id.clone(),
                ts_ms: event.ts_ms,
                funding_rate,
                mark_price,
            });
        }
    }
    let provider_funding_events_seen = !funding_events.is_empty();
    // Provider funding observations always take precedence. Only when none were
    // supplied do we apply the explicitly Assumed schedule rate at inferred
    // instrument funding intervals, using the last mark observed before settlement.
    let mut assumed_funding_settlements = 0usize;
    if funding_events.is_empty() {
        if let Some(rate_bps) = funding_bps_per_interval {
            if !rate_bps.is_finite() || rate_bps <= -10_000.0 || rate_bps >= 10_000.0 {
                return Err("assumed funding rate must be finite and between -10000 and 10000 basis points".into());
            }
            if let Some(interval_ms) = instrument.derivative_definition.as_ref()
                .and_then(|terms| terms.funding_interval_ms).filter(|value| *value > 0) {
                let rate = (rate_bps / 10_000.0).to_string().parse::<Decimal>()
                    .map_err(|_| "assumed funding rate cannot be represented as Decimal")?;
                let mut latest_mark: Option<(i64, Decimal)> = None;
                let mut next_settlement = None;
                for event in &ordered {
                    if event.event_type != "mark_price" { continue; }
                    while let Some(settlement) = next_settlement.filter(|value| event.ts_ms >= *value) {
                        if let Some((mark_ts, mark_price)) = latest_mark {
                            if settlement.saturating_sub(mark_ts) <= interval_ms {
                                funding_events.push(FundingEvent {
                                    instrument_id: instrument.instrument_id.clone(),
                                    ts_ms: settlement,
                                    funding_rate: rate,
                                    mark_price: Some(mark_price),
                                });
                                assumed_funding_settlements += 1;
                            }
                        }
                        next_settlement = settlement.checked_add(interval_ms);
                    }
                    if let Some(price) = event.price.filter(|value| value.is_finite() && *value > 0.0) {
                        let mark = price.to_string().parse::<Decimal>()
                            .map_err(|_| "assumed funding mark cannot be represented as Decimal")?;
                        latest_mark = Some((event.ts_ms, mark));
                        if next_settlement.is_none() {
                            next_settlement = event.ts_ms.checked_add(interval_ms);
                        }
                    }
                }
            }
        }
    }
    funding_events.sort_by_key(|event| event.ts_ms);
    let simulation=simulate_provider_execution_with_funding(
        instrument,assumptions.clone(),initial_equity,&intents,&windows,&funding_events
    )?;
    let initial=initial_equity.to_string().parse::<f64>().map_err(|_|"initial equity conversion failed")?;
    let final_equity=simulation.ending_equity.to_string().parse::<f64>().map_err(|_|"ending equity conversion failed")?;
    let to_f64=|value:Decimal| value.to_string().parse::<f64>().unwrap_or(0.0);
    let curve=simulation.equity_curve.iter().map(|point|ReplayEquityPoint{
        ts_ms:point.ts_ms,equity:to_f64(point.equity),mark_price:to_f64(point.mark_price),
        exposure_pct:to_f64(point.exposure_pct),
    }).collect::<Vec<_>>();
    let mut peak=initial.max(0.0);
    let mut max_drawdown_pct:f64=0.0;
    for point in &curve {peak=peak.max(point.equity);if peak>0.0{max_drawdown_pct=max_drawdown_pct.max((peak-point.equity)/peak*100.0);}}
    let mut coverage=ReplayEventCoverage::default();
    for event in &ordered {
        match event.event_type.as_str() {
            "trade"|"bar"=>coverage.trade_events+=1,"book"=>coverage.book_events+=1,
            "funding"=>coverage.funding_events+=1,"mark_price"=>coverage.mark_price_events+=1,
            "open_interest"=>coverage.open_interest_events+=1,"liquidation"=>coverage.liquidation_events+=1,_=>{}
        }
        if event.price.is_some()||event.bid.is_some()||event.ask.is_some(){coverage.executable_observations+=1;}
    }
    let mut filled_by_decision=HashMap::<String,Decimal>::new();
    for fill in &simulation.fills {*filled_by_decision.entry(fill.decision_id.clone()).or_default()+=fill.quantity;}
    let intent_by_id=intents.iter().map(|intent|(intent.decision_id.as_str(),intent)).collect::<HashMap<_,_>>();
    let fills=simulation.fills.iter().map(|fill|{
        let intent=intent_by_id.get(fill.decision_id.as_str()).copied();
        let target=intent.map(|value|value.quantity).unwrap_or(fill.quantity);
        let filled=filled_by_decision.get(&fill.decision_id).copied().unwrap_or(fill.quantity);
        let remaining=(target-filled).max(Decimal::ZERO);
        let equity_after=curve.iter().find(|point|point.ts_ms==fill.ts_ms).map(|point|point.equity).unwrap_or(final_equity);
        ReplayFill{
            order_id:fill.decision_id.clone(),
            status:if remaining>Decimal::ZERO{ReplayOrderStatus::PartiallyFilled}else{ReplayOrderStatus::Filled},
            ts_ms:fill.ts_ms,event_id:format!("decimal:{}:{}",fill.ts_ms,fill.decision_id),
            action:match fill.side{OrderSide::Buy=>"BUY".into(),OrderSide::Sell=>"SELL".into()},
            price:to_f64(fill.price),quantity:to_f64(fill.quantity),fee:to_f64(fill.fee),
            slippage_cost:to_f64(fill.slippage_cost),realized_pnl:to_f64(fill.realized_pnl),
            equity_after,reason:if fill.forced_liquidation{"shared Decimal maintenance stop-out".into()}else{"shared Decimal provider execution".into()},
            decision_ts_ms:intent.map(|value|value.decision_ts_ms).unwrap_or(fill.ts_ms),
            decision_event_id:fill.decision_id.clone(),submitted_ts_ms:intent.map(|value|value.decision_ts_ms).unwrap_or(fill.ts_ms),
            submitted_event_id:fill.decision_id.clone(),target_quantity:to_f64(target),
            filled_quantity:to_f64(filled),remaining_quantity:to_f64(remaining),
            market_impact_bps:0.0,market_impact_cost:0.0,
        }
    }).collect::<Vec<_>>();
    let realized=fills.iter().filter(|fill|fill.realized_pnl.abs()>f64::EPSILON).map(|fill|fill.realized_pnl).collect::<Vec<_>>();
    let wins=realized.iter().filter(|value|**value>0.0).count();
    let losses=realized.iter().filter(|value|**value<0.0).count();
    let gross_wins=realized.iter().filter(|value|**value>0.0).sum::<f64>();
    let gross_losses=realized.iter().filter(|value|**value<0.0).map(|value|value.abs()).sum::<f64>();
    let mut gaps=ordered.windows(2).map(|pair|pair[1].ts_ms.saturating_sub(pair[0].ts_ms)).collect::<Vec<_>>();
    gaps.sort_unstable();
    let max_gap=gaps.last().copied().unwrap_or(0);
    let buy_decisions=decisions.iter().filter(|decision|decision.action.eq_ignore_ascii_case("buy")).count();
    let sell_decisions=decisions.iter().filter(|decision|decision.action.eq_ignore_ascii_case("sell")).count();
    let wait_decisions=decisions.len().saturating_sub(buy_decisions+sell_decisions);
    let last_decision=decisions.last().map(|decision|ReplayDecision{
        action:decision.action.to_ascii_lowercase(),
        reason:decision.reason.clone().unwrap_or_else(||"state-paced engine decision".into()),
        score:decision.score,alignment:None,angle_radians:None,feature_trace:None,measure_trace:None,
        engine_mechanics:decision.vector_trace.clone(),market_mechanics:decision.market_mechanics.clone(),
    });
    let unfilled_pending_order=simulation.remaining_quantity.gt(&Decimal::ZERO).then(||{
        let intent=intents.iter().find(|intent|filled_by_decision.get(&intent.decision_id).copied().unwrap_or_default()<intent.quantity);
        intent.map(|intent|{
            let filled=filled_by_decision.get(&intent.decision_id).copied().unwrap_or_default();
            ReplayPendingOrder{order_id:intent.decision_id.clone(),status:if filled>Decimal::ZERO{ReplayOrderStatus::PartiallyFilled}else{ReplayOrderStatus::Pending},
                action:match intent.side{OrderSide::Buy=>"BUY".into(),OrderSide::Sell=>"SELL".into()},
                decision_ts_ms:intent.decision_ts_ms,decision_event_id:intent.decision_id.clone(),
                submitted_ts_ms:intent.decision_ts_ms,submitted_event_id:intent.decision_id.clone(),
                target_quantity:Some(to_f64(intent.quantity)),filled_quantity:to_f64(filled),
                remaining_quantity:Some(to_f64((intent.quantity-filled).max(Decimal::ZERO))),
                reason:"unfilled remainder retained by shared Decimal simulator".into()}
        })
    }).flatten();
    Ok(ReplayResult{
        symbol:ordered[0].symbol.clone(),venue:ordered[0].venue.clone(),
        strategy_key:"qoin-state-paced-decimal".into(),strategy_version:model_version.into(),algorithm_version:model_version.into(),
        from_ts_ms:ordered.first().map(|event|event.ts_ms).unwrap_or(0),to_ts_ms:ordered.last().map(|event|event.ts_ms).unwrap_or(0),
        events_replayed:ordered.len(),max_event_gap_ms:max_gap,event_gaps_over_5m:gaps.iter().filter(|gap|**gap>300_000).count(),
        event_coverage:coverage,data_quality_warnings:Vec::new(),decisions:decisions.len(),buy_decisions,sell_decisions,wait_decisions,
        initial_capital:initial,final_equity,net_pnl:final_equity-initial,
        net_return_pct:if initial>0.0{(final_equity/initial-1.0)*100.0}else{0.0},max_drawdown_pct,
        annualized_return_pct:None,annualized_volatility_pct:None,sharpe_ratio:None,sortino_ratio:None,calmar_ratio:None,
        max_drawdown_recovery_hours:None,trade_count:realized.len(),
        win_rate_pct:if wins+losses>0{Some(wins as f64/(wins+losses) as f64*100.0)}else{None},
        profit_factor:if gross_losses>0.0{Some(gross_wins/gross_losses)}else{None},
        expectancy_per_exit_order:if !realized.is_empty(){Some(realized.iter().sum::<f64>()/realized.len() as f64)}else{None},
        turnover_quote:to_f64(simulation.turnover_account),
        average_exposure_pct:if !curve.is_empty(){Some(curve.iter().map(|point|point.exposure_pct).sum::<f64>()/curve.len() as f64)}else{None},
        equity_curve:curve,frames:Vec::new(),fees_paid:to_f64(simulation.fees_paid),
        slippage_paid:to_f64(simulation.slippage_paid),net_funding_cashflow:to_f64(simulation.net_funding_cashflow),
        funding_settlements:simulation.funding_settlements,
        funding_settlements_skipped_missing_mark:simulation.funding_settlements_skipped_missing_mark,
        fee_bps:to_f64(assumptions.taker_fee_bps),
        slippage_bps:to_f64(assumptions.slippage_bps),latency_ms:assumptions.latency_ms,
        max_participation_rate:to_f64(assumptions.max_participation),market_impact_bps:0.0,market_impact_paid:0.0,
        fills,last_decision,unfilled_pending_order,execution_stress_scenarios:Vec::new(),adaptive_v2_state:None,
        assumptions:{
            let mut notes=vec![serde_json::to_string(&simulation.assumptions).unwrap_or_else(|_|"Decimal provider execution assumptions".into())];
            if assumed_funding_settlements > 0 {
                notes.push(format!("Assumed funding schedule applied at {} inferred interval settlements; provider funding events were absent.", assumed_funding_settlements));
            } else if funding_bps_per_interval.is_some() && !provider_funding_events_seen {
                notes.push("Assumed funding schedule was available, but no funding settlement was charged because no complete interval with an eligible pre-settlement mark and open position was observed.".into());
            }
            notes
        },
    })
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
            derivative_definition: None,
        }
    }

    fn attach_perpetual_terms(spec: &mut InstrumentSpec, inverse: bool, contract_value: Option<Decimal>) {
        spec.asset_class = AssetClass::Derivative;
        spec.derivative_definition = Some(crate::market_instrument::InstrumentDefinition {
            instrument_id: spec.instrument_id.clone(),
            market_class: crate::market_instrument::MarketClass::PerpetualSwap,
            venue_id: spec.venue_id.clone(),
            native_symbol: spec.broker_symbol.clone(),
            underlying_instrument_id: Some(format!(
                "spot:{}{}",
                spec.base_currency.as_deref().unwrap_or("BTC"),
                spec.quote_currency
            )),
            base_currency: spec.base_currency.clone(),
            quote_currency: spec.quote_currency.clone(),
            settlement_currency: spec.settlement_currency.clone(),
            contract_multiplier: spec.contract_multiplier,
            tick_size: spec.tick_size,
            quantity_step: spec.quantity_step,
            activity_threshold: None,
            expiry_ts_ms: None,
            strike_price: None,
            option_right: None,
            settlement_type: Some(crate::market_instrument::SettlementType::Cash),
            exercise_style: None,
            margin_currency: Some(spec.settlement_currency.clone()),
            inverse,
            contract_value,
            funding_interval_ms: Some(28_800_000),
            last_trade_ts_ms: None,
            delivery_ts_ms: None,
        });
    }

    fn linear_perpetual_spec() -> InstrumentSpec {
        let mut spec = provider_spec(
            "test-provider", "BTCUSDT", AssetClass::Derivative, QuantityUnit::Contracts,
            Some("BTC"), "USDT", "USDT", Decimal::ONE, Decimal::new(1, 1), Decimal::new(1, 3),
        );
        spec.derivative_definition = Some(crate::market_instrument::InstrumentDefinition {
            instrument_id: spec.instrument_id.clone(),
            market_class: crate::market_instrument::MarketClass::PerpetualSwap,
            venue_id: spec.venue_id.clone(),
            native_symbol: spec.broker_symbol.clone(),
            underlying_instrument_id: Some("crypto:BTC".into()),
            base_currency: Some("BTC".into()),
            quote_currency: "USDT".into(),
            settlement_currency: "USDT".into(),
            contract_multiplier: Decimal::ONE,
            tick_size: spec.tick_size,
            quantity_step: spec.quantity_step,
            activity_threshold: None,
            expiry_ts_ms: None,
            strike_price: None,
            option_right: None,
            settlement_type: Some(crate::market_instrument::SettlementType::Cash),
            exercise_style: None,
            margin_currency: Some("USDT".into()),
            inverse: false,
            contract_value: None,
            funding_interval_ms: Some(28_800_000),
            last_trade_ts_ms: None,
            delivery_ts_ms: None,
        });
        spec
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
            allow_short: true,
            account_currency: "USD".into(),
            calendar_id: "always_open_test".into(),
        }
    }

#[allow(clippy::too_many_arguments)]
    fn provider_spec(
        broker: &str, symbol: &str, asset_class: AssetClass, quantity_unit: QuantityUnit,
        base: Option<&str>, quote: &str, settlement: &str, multiplier: Decimal,
        tick: Decimal, step: Decimal,
    ) -> InstrumentSpec {
        InstrumentSpec {
            instrument_id: symbol.into(), broker_id: broker.into(), venue_id: broker.into(),
            broker_symbol: symbol.into(), asset_class, base_currency: base.map(str::to_owned),
            quote_currency: quote.into(), settlement_currency: settlement.into(),
            quantity_unit, contract_multiplier: multiplier, tick_size: tick,
            quantity_step: step, minimum_quantity: step, minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE, conversion_rate_observed_at_ms: 1,derivative_definition: None,
        }
    }

#[allow(clippy::too_many_arguments)]
    fn assert_provider_fill_fee_and_stop_out(
        spec: InstrumentSpec, model: ExecutionContractModel, account: &str,
        leverage: Decimal, maintenance: Decimal, initial: Decimal, quantity: Decimal,
        entry: Decimal, adverse_close: Decimal, expected_fee: Decimal,
    ) {
        let mut assumptions = assumptions(Decimal::from(10));
        assumptions.contract_model = model;
        assumptions.account_currency = account.into();
        assumptions.leverage = leverage;
        assumptions.maintenance_margin_rate = maintenance;
        let result = simulate_provider_execution(
            &spec, assumptions, initial,
            &[ExecutionIntent {
                decision_id: format!("{}:known-fill", spec.broker_id),
                decision_ts_ms: 1_000, side: OrderSide::Buy, quantity,
            }],
            &[
                ExecutionWindow {
                    ts_ms: 2_000, open: entry, close: entry,
                    volume: quantity * Decimal::from(2), session_open: true,
                },
                ExecutionWindow {
                    ts_ms: 3_000, open: adverse_close, close: adverse_close,
                    volume: quantity * Decimal::from(2), session_open: true,
                },
            ],
        ).unwrap();
        assert_eq!(result.fills[0].price, entry);
        assert_eq!(result.fills[0].quantity, quantity);
        assert_eq!(result.fills[0].fee, expected_fee);
        assert!(result.stopped_out);
        assert!(result.fills.last().unwrap().forced_liquidation);
        assert_eq!(result.open_position_quantity, Decimal::ZERO);
    }

    #[test]
    fn alpaca_equity_shared_simulator_known_fill_fee_and_stop_out() {
        assert_provider_fill_fee_and_stop_out(
            provider_spec("alpaca", "AAPL", AssetClass::Equity, QuantityUnit::Shares,
                None, "USD", "USD", Decimal::ONE, Decimal::new(1, 2), Decimal::new(1, 4)),
            ExecutionContractModel::Equity, "USD", Decimal::ONE, Decimal::new(25, 2),
            Decimal::from(1_000), Decimal::from(10), Decimal::from(100), Decimal::new(1, 2),
            Decimal::ONE,
        );
    }

    #[test]
    fn exness_forex_shared_simulator_known_fill_fee_and_stop_out() {
        assert_provider_fill_fee_and_stop_out(
            provider_spec("exness", "EURUSD", AssetClass::Forex, QuantityUnit::Lots,
                Some("EUR"), "USD", "USD", Decimal::from(100_000),
                Decimal::new(1, 5), Decimal::new(1, 2)),
            ExecutionContractModel::Forex, "USD", Decimal::from(30), Decimal::new(5, 1),
            Decimal::from(110_000), Decimal::ONE, Decimal::new(11, 1), Decimal::new(1, 3),
            Decimal::from(110),
        );
    }

    #[test]
    fn binance_usdm_shared_simulator_known_fill_fee_and_stop_out() {
        let mut spec = provider_spec("binance_usdm", "BTCUSDT", AssetClass::Crypto, QuantityUnit::Contracts,
            Some("BTC"), "USDT", "USDT", Decimal::ONE, Decimal::new(1, 2), Decimal::ONE);
        attach_perpetual_terms(&mut spec, false, None);
        assert_provider_fill_fee_and_stop_out(
            spec,
            ExecutionContractModel::Linear, "USDT", Decimal::from(10), Decimal::new(5, 1),
            Decimal::from(100), Decimal::from(10), Decimal::from(100), Decimal::new(1, 2),
            Decimal::ONE,
        );
    }

    #[test]
    fn binance_spot_shared_simulator_known_fill_fee_and_stop_out() {
        assert_provider_fill_fee_and_stop_out(
            provider_spec("binance_spot", "BTCUSDT", AssetClass::Crypto, QuantityUnit::BaseUnits,
                Some("BTC"), "USDT", "USDT", Decimal::ONE,
                Decimal::new(1, 2), Decimal::new(1, 5)),
            ExecutionContractModel::Spot, "USDT", Decimal::ONE, Decimal::new(25, 2),
            Decimal::from(1_000), Decimal::from(10), Decimal::from(100), Decimal::new(1, 2),
            Decimal::ONE,
        );
    }

    #[test]
    fn binance_coinm_shared_simulator_known_fill_fee_and_coin_margin_stop_out() {
        let mut spec = provider_spec("binance_coinm", "BTCUSD_PERP", AssetClass::Crypto, QuantityUnit::Contracts,
            Some("BTC"), "USD", "BTC", Decimal::from(100), Decimal::ONE, Decimal::ONE);
        attach_perpetual_terms(&mut spec, true, Some(Decimal::from(100)));
        assert_provider_fill_fee_and_stop_out(
            spec,
            ExecutionContractModel::Inverse, "BTC", Decimal::from(10), Decimal::new(5, 1),
            Decimal::new(1, 1), Decimal::from(100), Decimal::from(10_000), Decimal::from(1_000),
            Decimal::new(1, 3),
        );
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
                close: Decimal::from(100),
                volume: Decimal::from(10),
                session_open: true,
            }],
        ).unwrap();
        assert_eq!(result.fills.len(), 2);
        assert!(result.stopped_out);
        assert!(result.fills[1].forced_liquidation);
        assert_eq!(result.open_position_quantity, Decimal::ZERO);
        assert_eq!(result.ending_equity, Decimal::ZERO);
        assert_eq!(result.peak_margin_used, Decimal::from(100));
    }



    #[test]
    fn stop_out_liquidation_uses_adverse_tick_rounded_price() {
        let mut model=assumptions(Decimal::ZERO);
        model.slippage_bps=Decimal::from(10);
        // The position is 100x levered so the adverse mark breaches
        // maintenance margin and exercises the forced-liquidation path.
        model.leverage=Decimal::from(100);
        let result=simulate_provider_execution(&instrument(),model,Decimal::from(2),
            &[ExecutionIntent{decision_id:"stopped-long".into(),decision_ts_ms:1_000,side:OrderSide::Buy,quantity:Decimal::ONE}],
            &[ExecutionWindow{ts_ms:2_000,open:Decimal::from(100),close:Decimal::from(49),volume:Decimal::from(10),session_open:true}]).unwrap();
        assert!(result.stopped_out);
        let liquidation=result.fills.last().unwrap();
        assert!(liquidation.forced_liquidation);
        assert_eq!(liquidation.side,OrderSide::Sell);
        assert!(liquidation.price<Decimal::from(49));
        assert_eq!(result.open_position_quantity,Decimal::ZERO);
        assert!(result.ending_equity<Decimal::from(49));
    }

    #[test]
    fn latency_defers_fill_and_buy_prices_round_up_to_the_instrument_tick() {
        let mut model=assumptions(Decimal::ZERO);
        model.latency_ms=1_000;
        model.slippage_bps=Decimal::from(5);
        let result=simulate_provider_execution(&instrument(),model,Decimal::from(1_000),
            &[ExecutionIntent{decision_id:"delayed".into(),decision_ts_ms:1_000,side:OrderSide::Buy,quantity:Decimal::ONE}],
            &[
                ExecutionWindow{ts_ms:1_500,open:Decimal::from(100),close:Decimal::from(100),volume:Decimal::from(10),session_open:true},
                ExecutionWindow{ts_ms:2_001,open:Decimal::from(100),close:Decimal::from(100),volume:Decimal::from(10),session_open:true},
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
            &[ExecutionWindow{ts_ms:2_000,open:Decimal::from(100),close:Decimal::from(100),volume:Decimal::from(10),session_open:true}]).unwrap();
        assert_eq!(result.fills.len(),1);
        assert_eq!(result.fills[0].quantity,Decimal::ONE);
        assert!(result.fills[0].notional_account>=Decimal::from(60));
    }


    #[test]
    fn spot_crypto_cannot_be_relabelled_as_linear_or_inverse_derivatives() {
        let spot = provider_spec(
            "binance_spot", "BTCUSDT", AssetClass::Crypto, QuantityUnit::BaseUnits,
            Some("BTC"), "USDT", "USDT", Decimal::ONE, Decimal::new(1, 2), Decimal::new(1, 5),
        );
        let mut linear = assumptions(Decimal::ZERO);
        linear.contract_model = ExecutionContractModel::Linear;
        linear.account_currency = "USDT".into();
        assert!(validate_backtest_instrument(&spot, &linear).is_err());

        let mut inverse = linear.clone();
        inverse.contract_model = ExecutionContractModel::Inverse;
        inverse.account_currency = "BTC".into();
        assert!(validate_backtest_instrument(&spot, &inverse).is_err());
    }

    #[test]
    fn option_contracts_fail_closed_until_premium_underlying_and_expiry_streams_are_available() {
        let mut spec = provider_spec(
            "binance_options", "BTC-USD-260101-C-50000", AssetClass::Derivative,
            QuantityUnit::Contracts, Some("BTC"), "USDT", "USDT", Decimal::ONE,
            Decimal::new(1, 8), Decimal::new(1, 8),
        );
        spec.derivative_definition = Some(crate::market_instrument::InstrumentDefinition {
            instrument_id: spec.instrument_id.clone(),
            market_class: crate::market_instrument::MarketClass::Option,
            venue_id: "binance_options".into(), native_symbol: spec.broker_symbol.clone(),
            underlying_instrument_id: Some("binance_options:BTCUSDT".into()),
            base_currency: Some("BTC".into()), quote_currency: "USDT".into(),
            settlement_currency: "USDT".into(), contract_multiplier: Decimal::ONE,
            tick_size: spec.tick_size, quantity_step: spec.quantity_step,
            activity_threshold: None,
            expiry_ts_ms: Some(1_900_000_000_000), strike_price: Some(Decimal::from(50_000)),
            option_right: Some(crate::market_instrument::OptionRight::Call),
            settlement_type: Some(crate::market_instrument::SettlementType::Cash),
            exercise_style: Some(crate::market_instrument::OptionExerciseStyle::European),
            margin_currency: Some("USDT".into()), inverse: false, contract_value: None,
            funding_interval_ms: None, last_trade_ts_ms: None, delivery_ts_ms: None,
        });
        let mut model = assumptions(Decimal::ZERO);
        model.contract_model = ExecutionContractModel::Linear;
        model.account_currency = "USDT".into();
        assert!(validate_backtest_instrument(&spec, &model).is_err());
    }

    #[test]
    fn decimal_replay_applies_funding_rate_carried_on_mark_price_event() {
        let spec = linear_perpetual_spec();
        let mut model = assumptions(Decimal::ZERO);
        model.contract_model = ExecutionContractModel::Linear;
        model.account_currency = "USDT".into();
        let event = |event_id: &str, event_type: &str, ts_ms: i64, price: f64, funding_rate: Option<f64>| ReplayEvent {
            event_id: event_id.into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: event_type.into(), ts_ms, price: Some(price), size: Some(10.0),
            side: None, bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate, open_interest: None, liquidation_side: None,
        };
        let events = vec![
            event("decision-1", "trade", 1_000, 100.0, None),
            event("fill-window", "trade", 2_000, 100.0, None),
            // Binance carries the funding rate on this mark_price event.
            event("funding-mark", "mark_price", 28_800_000, 100.0, Some(0.01)),
        ];
        let decisions = [crate::state_paced_backtest::StatePacedBacktestDecision {
            decision_at_ms: 1_000,
            decision_event_id: "decision-1".into(),
            action: "buy".into(),
            decision_size: Some(1.0),
            ..Default::default()
        }];
        let result = replay_with_decimal_provider_execution_with_funding_assumption(
            events, &decisions, "cost-schedule-test", &spec, model,
            Decimal::from(1_000), true, |_| true, Some(10.0),
        ).unwrap();
        assert_eq!(result.funding_settlements, 1);
        assert_eq!(result.net_funding_cashflow, -1.0);
        assert!(result.assumptions.iter().all(|note| !note.contains("provider funding events were absent")));
    }

    #[test]
    fn perpetual_funding_is_charged_to_open_long_positions_at_provider_mark() {
        let spec = linear_perpetual_spec();
        let mut model = assumptions(Decimal::ZERO);
        model.contract_model = ExecutionContractModel::Linear;
        model.account_currency = "USDT".into();
        let result = simulate_provider_execution_with_funding(
            &spec, model, Decimal::from(1_000),
            &[ExecutionIntent {
                decision_id: "funding-long".into(), decision_ts_ms: 1_000,
                side: OrderSide::Buy, quantity: Decimal::ONE,
            }],
            &[
                ExecutionWindow { ts_ms: 2_000, open: Decimal::from(100), close: Decimal::from(100), volume: Decimal::from(10), session_open: true },
                ExecutionWindow { ts_ms: 28_800_000, open: Decimal::from(100), close: Decimal::from(100), volume: Decimal::from(10), session_open: true },
            ],
            &[FundingEvent {
                instrument_id: spec.instrument_id.clone(),
                ts_ms: 28_800_000,
                funding_rate: Decimal::new(1, 2),
                mark_price: Some(Decimal::from(100)),
            }],
        ).unwrap();
        assert_eq!(result.net_funding_cashflow, Decimal::from(-1));
        assert_eq!(result.funding_settlements, 1);
        assert_eq!(result.funding_settlements_skipped_missing_mark, 0);
        assert_eq!(result.ending_equity, Decimal::from(999));
    }

    #[test]
    fn perpetual_funding_without_a_mark_is_reported_and_not_guessed() {
        let spec = linear_perpetual_spec();
        let mut model = assumptions(Decimal::ZERO);
        model.contract_model = ExecutionContractModel::Linear;
        model.account_currency = "USDT".into();
        let result = simulate_provider_execution_with_funding(
            &spec, model, Decimal::from(1_000),
            &[ExecutionIntent {
                decision_id: "funding-missing-mark".into(), decision_ts_ms: 1_000,
                side: OrderSide::Buy, quantity: Decimal::ONE,
            }],
            &[
                ExecutionWindow { ts_ms: 2_000, open: Decimal::from(100), close: Decimal::from(100), volume: Decimal::from(10), session_open: true },
                ExecutionWindow { ts_ms: 28_800_000, open: Decimal::from(100), close: Decimal::from(100), volume: Decimal::from(10), session_open: true },
            ],
            &[FundingEvent {
                instrument_id: spec.instrument_id.clone(),
                ts_ms: 28_800_000,
                funding_rate: Decimal::new(1, 2),
                mark_price: None,
            }],
        ).unwrap();
        assert_eq!(result.net_funding_cashflow, Decimal::ZERO);
        assert_eq!(result.funding_settlements, 0);
        assert_eq!(result.funding_settlements_skipped_missing_mark, 1);
        assert_eq!(result.ending_equity, Decimal::from(1_000));
    }

    #[test]
    fn inverse_contract_notional_is_face_value_divided_by_price_in_settlement_coin() {
        let mut spec=InstrumentSpec{instrument_id:"BTCUSD_PERP".into(),broker_id:"binance_coinm".into(),venue_id:"binance_coinm".into(),
         broker_symbol:"BTCUSD_PERP".into(),asset_class:AssetClass::Crypto,base_currency:Some("BTC".into()),
         quote_currency:"USD".into(),settlement_currency:"BTC".into(),quantity_unit:QuantityUnit::Contracts,
         contract_multiplier:Decimal::from(100),tick_size:Decimal::ONE,quantity_step:Decimal::ONE,
         minimum_quantity:Decimal::ONE,minimum_notional:None,price_currency_to_account_rate:Decimal::ONE,conversion_rate_observed_at_ms:1,derivative_definition:None};
        attach_perpetual_terms(&mut spec, true, Some(Decimal::from(100)));
        let mut model=assumptions(Decimal::ZERO);model.contract_model=ExecutionContractModel::Inverse;model.account_currency="BTC".into();
        let result=simulate_provider_execution(&spec,model,Decimal::ONE,
         &[ExecutionIntent{decision_id:"inverse-1".into(),decision_ts_ms:1_000,side:OrderSide::Buy,quantity:Decimal::ONE}],
         &[ExecutionWindow{ts_ms:2_000,open:Decimal::from(10_000),close:Decimal::from(10_000),volume:Decimal::from(10),session_open:true}]).unwrap();
        assert_eq!(result.turnover_account,Decimal::new(1,2));
    }



    #[test]
    fn inverse_contract_round_trip_realizes_pnl_in_settlement_currency() {
        let mut spec=instrument();
        spec.instrument_id="BTCUSD_PERP".into();
        spec.broker_symbol="BTCUSD_PERP".into();
        spec.asset_class=AssetClass::Derivative;
        spec.venue_id="binance_coinm".into();
        spec.base_currency=Some("BTC".into());
        spec.quote_currency="USD".into();
        spec.settlement_currency="BTC".into();
        spec.quantity_unit=QuantityUnit::Contracts;
        spec.contract_multiplier=Decimal::ONE;
        spec.tick_size=Decimal::ONE;
        spec.derivative_definition=Some(crate::market_instrument::InstrumentDefinition {
            instrument_id: spec.instrument_id.clone(),
            market_class: crate::market_instrument::MarketClass::PerpetualSwap,
            venue_id: "binance_coinm".into(), native_symbol: "BTCUSD_PERP".into(),
            underlying_instrument_id: Some("crypto:BTC".into()),
            base_currency: Some("BTC".into()), quote_currency: "USD".into(),
            settlement_currency: "BTC".into(), contract_multiplier: Decimal::ONE,
            tick_size: Decimal::ONE, quantity_step: Decimal::ONE, expiry_ts_ms: None,
            activity_threshold: None,
            strike_price: None, option_right: None,
            settlement_type: Some(crate::market_instrument::SettlementType::Cash),
            exercise_style: None, margin_currency: Some("BTC".into()), inverse: true,
            contract_value: Some(Decimal::from(100)), funding_interval_ms: Some(28_800_000),
            last_trade_ts_ms: None, delivery_ts_ms: None,
        });
        let mut model=assumptions(Decimal::ZERO);
        model.contract_model=ExecutionContractModel::Inverse;
        model.account_currency="BTC".into();
        let result=simulate_provider_execution(&spec,model,Decimal::ONE,
            &[
                ExecutionIntent{decision_id:"open-inverse".into(),decision_ts_ms:1_000,side:OrderSide::Buy,quantity:Decimal::ONE},
                ExecutionIntent{decision_id:"close-inverse".into(),decision_ts_ms:2_000,side:OrderSide::Sell,quantity:Decimal::ONE},
            ],
            &[
                ExecutionWindow{ts_ms:2_000,open:Decimal::from(10_000),close:Decimal::from(10_000),volume:Decimal::from(10),session_open:true},
                ExecutionWindow{ts_ms:3_000,open:Decimal::from(11_000),close:Decimal::from(11_000),volume:Decimal::from(10),session_open:true},
            ]).unwrap();
        let expected=Decimal::from(100)*(Decimal::new(1,4)-Decimal::ONE/Decimal::from(11_000));
        assert!((result.realized_pnl-expected).abs()<Decimal::new(1,12));
        assert_eq!(result.open_position_quantity,Decimal::ZERO);
    }

    #[test]
    fn opposite_fill_realizes_linear_pnl_and_closes_the_net_position() {
        let result=simulate_provider_execution(&instrument(),assumptions(Decimal::ZERO),Decimal::from(1_000),
            &[
                ExecutionIntent{decision_id:"open-long".into(),decision_ts_ms:1_000,side:OrderSide::Buy,quantity:Decimal::ONE},
                ExecutionIntent{decision_id:"close-long".into(),decision_ts_ms:2_000,side:OrderSide::Sell,quantity:Decimal::ONE},
            ],
            &[
                ExecutionWindow{ts_ms:2_000,open:Decimal::from(100),close:Decimal::from(105),volume:Decimal::from(10),session_open:true},
                ExecutionWindow{ts_ms:3_000,open:Decimal::from(110),close:Decimal::from(110),volume:Decimal::from(10),session_open:true},
            ]).unwrap();
        assert_eq!(result.fills.len(),2);
        assert_eq!(result.realized_pnl,Decimal::from(10));
        assert_eq!(result.open_position_quantity,Decimal::ZERO);
        assert_eq!(result.ending_equity,Decimal::from(1_010));
    }

    #[test]
    fn long_only_profile_cannot_reverse_position_after_a_partial_entry() {
        let mut model=assumptions(Decimal::ZERO);
        model.allow_short=false;
        model.remainder_policy=RemainderPolicy::Cancel;
        let result=simulate_provider_execution(&instrument(),model,Decimal::from(1_000),
            &[
                ExecutionIntent{decision_id:"long-only-entry".into(),decision_ts_ms:1_000,side:OrderSide::Buy,quantity:Decimal::ONE},
                ExecutionIntent{decision_id:"oversized-close".into(),decision_ts_ms:2_000,side:OrderSide::Sell,quantity:Decimal::from(2)},
            ],
            &[
                ExecutionWindow{ts_ms:2_000,open:Decimal::from(100),close:Decimal::from(100),volume:Decimal::ONE,session_open:true},
                ExecutionWindow{ts_ms:3_000,open:Decimal::from(100),close:Decimal::from(100),volume:Decimal::from(10),session_open:true},
            ]).unwrap();
        assert_eq!(result.open_position_quantity,Decimal::ZERO);
        assert_eq!(result.fills.len(),2);
        assert_eq!(result.fills[1].quantity,Decimal::ONE);
        assert_eq!(result.cancelled_quantity,Decimal::ONE);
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
                close: Decimal::from(100),
                volume: Decimal::from(10),
                session_open: true,
            }],
        ).unwrap();
        assert!(result.fills.is_empty());
        assert!(!result.stopped_out);
        assert_eq!(result.remaining_quantity, Decimal::ONE);
    }
}
