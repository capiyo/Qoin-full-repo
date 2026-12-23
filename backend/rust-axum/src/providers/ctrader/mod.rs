//! cTrader Open API provider adapter module. Account-scoped market data is enabled; unsupported execution remains fail-closed.
pub mod broker_adapter;
pub use broker_adapter::CTraderBrokerAdapter;
