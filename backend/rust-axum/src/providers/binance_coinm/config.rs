//! Binance COIN-M historical source request contract and bounded source settings.
use serde::Deserialize;
pub(crate) const BINANCE_COINM_AGG_TRADES:&str="https://dapi.binance.com/dapi/v1/aggTrades";
pub(crate) const BINANCE_COINM_FUNDING:&str="https://dapi.binance.com/dapi/v1/fundingRate";
pub(crate) const BINANCE_COINM_OPEN_INTEREST:&str="https://dapi.binance.com/futures/data/openInterestHist";
pub(crate) const BINANCE_COINM_MARK_PRICE_KLINES:&str="https://dapi.binance.com/dapi/v1/markPriceKlines";
pub(crate) const BINANCE_COINM_EXCHANGE_INFO:&str="https://dapi.binance.com/dapi/v1/exchangeInfo";
pub(crate) const OPEN_INTEREST_HISTORY_MS:i64=29*24*60*60*1_000;
pub(crate) const PAGE_LIMIT:u16=1_000;
pub(crate) const LIVE_OVERLAP_GUARD_MS:i64=5*60*1_000;
#[derive(Debug, Deserialize)]
pub(crate) struct BinanceCoinMStatePacedBacktestRequest {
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
