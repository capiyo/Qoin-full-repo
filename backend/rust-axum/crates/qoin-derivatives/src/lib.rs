//! Deterministic derivatives research primitives. No order routing or broker access.
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, PartialEq)]
pub enum DerivativesError {
    #[error("all numeric inputs must be finite")]
    NonFinite,
    #[error("spot, strike, volatility and time must be positive")]
    NonPositiveInput,
    #[error("rate, dividend yield and volatility must be in valid ranges")]
    InvalidParameter,
    #[error("option expiry must be positive")]
    Expired,
    #[error("contract multiplier must be positive")]
    InvalidMultiplier,
}

fn finite(xs: &[f64]) -> bool { xs.iter().all(|x| x.is_finite()) }
fn norm_pdf(x: f64) -> f64 { (-0.5*x*x).exp() / (2.0*std::f64::consts::PI).sqrt() }
fn norm_cdf(x: f64) -> f64 {
    // Abramowitz-Stegun 7.1.26; absolute error is below 8e-8.
    let z=x.abs(); let t=1.0/(1.0+0.2316419*z);
    let p=1.0-norm_pdf(z)*(0.319381530*t-0.356563782*t.powi(2)+1.781477937*t.powi(3)-1.821255978*t.powi(4)+1.330274429*t.powi(5));
    if x < 0.0 { 1.0-p } else { p }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all="snake_case")]
pub enum OptionKind { Call, Put }

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct BlackScholesInput {
    pub kind: OptionKind, pub spot: f64, pub strike: f64, pub time_years: f64,
    pub risk_free_rate: f64, pub dividend_yield: f64, pub volatility: f64,
    pub multiplier: f64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct OptionMetrics {
    pub theoretical_price: f64, pub delta: f64, pub gamma: f64, pub vega_per_vol_point: f64,
    pub theta_per_day: f64, pub rho_per_rate_point: f64,
}

pub fn black_scholes(i: BlackScholesInput) -> Result<OptionMetrics, DerivativesError> {
    let x=[i.spot,i.strike,i.time_years,i.risk_free_rate,i.dividend_yield,i.volatility,i.multiplier];
    if !finite(&x) { return Err(DerivativesError::NonFinite); }
    if i.spot<=0.0 || i.strike<=0.0 || i.time_years<=0.0 || i.volatility<=0.0 { return Err(DerivativesError::NonPositiveInput); }
    if i.multiplier<=0.0 { return Err(DerivativesError::InvalidMultiplier); }
    if i.risk_free_rate<=-1.0 || i.dividend_yield<=-1.0 || i.volatility>10.0 { return Err(DerivativesError::InvalidParameter); }
    let s=i.spot; let k=i.strike; let t=i.time_years; let v=i.volatility; let r=i.risk_free_rate; let q=i.dividend_yield;
    let root=t.sqrt(); let d1=((s/k).ln()+(r-q+0.5*v*v)*t)/(v*root); let d2=d1-v*root;
    let disc_q=(-q*t).exp(); let disc_r=(-r*t).exp(); let pdf=norm_pdf(d1);
    let (price,delta,rho)=match i.kind {
        OptionKind::Call => (s*disc_q*norm_cdf(d1)-k*disc_r*norm_cdf(d2),disc_q*norm_cdf(d1),k*t*disc_r*norm_cdf(d2)/100.0),
        OptionKind::Put => (k*disc_r*norm_cdf(-d2)-s*disc_q*norm_cdf(-d1),disc_q*(norm_cdf(d1)-1.0),-k*t*disc_r*norm_cdf(-d2)/100.0),
    };
    let gamma=disc_q*pdf/(s*v*root);
    let vega=s*disc_q*pdf*root/100.0;
    let theta=match i.kind {
        OptionKind::Call => (-s*disc_q*pdf*v/(2.0*root)-r*k*disc_r*norm_cdf(d2)+q*s*disc_q*norm_cdf(d1))/365.0,
        OptionKind::Put => (-s*disc_q*pdf*v/(2.0*root)+r*k*disc_r*norm_cdf(-d2)-q*s*disc_q*norm_cdf(-d1))/365.0,
    };
    let metrics = OptionMetrics {
        theoretical_price: price * i.multiplier,
        delta: delta * i.multiplier,
        gamma: gamma * i.multiplier,
        vega_per_vol_point: vega * i.multiplier,
        theta_per_day: theta * i.multiplier,
        rho_per_rate_point: rho * i.multiplier,
    };
    if !finite(&[
        metrics.theoretical_price, metrics.delta, metrics.gamma,
        metrics.vega_per_vol_point, metrics.theta_per_day, metrics.rho_per_rate_point,
    ]) { return Err(DerivativesError::NonFinite); }
    Ok(metrics)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct FuturesFairValueInput { pub spot:f64, pub risk_free_rate:f64, pub dividend_yield:f64, pub time_years:f64, pub storage_cost_rate:f64 }
pub fn futures_fair_value(i:FuturesFairValueInput)->Result<f64,DerivativesError>{
    let x=[i.spot,i.risk_free_rate,i.dividend_yield,i.time_years,i.storage_cost_rate];
    if !finite(&x){return Err(DerivativesError::NonFinite)}
    if i.spot<=0.0||i.time_years<0.0{return Err(DerivativesError::NonPositiveInput)}
    if i.risk_free_rate<=-1.0 || i.dividend_yield<=-1.0 || i.storage_cost_rate<0.0 {
        return Err(DerivativesError::InvalidParameter);
    }
    let value = i.spot*((i.risk_free_rate+i.storage_cost_rate-i.dividend_yield)*i.time_years).exp();
    if !value.is_finite() { return Err(DerivativesError::NonFinite); }
    Ok(value)
}

/// Position direction for linear and inverse futures cash-flow calculations.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FuturesSide { Long, Short }

/// Contract-level cash-flow inputs for an inverse (coin-margined) future.
/// contract_value_quote is the fixed quote-currency face value of one contract.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct InverseFuturesCashflowInput {
    pub side: FuturesSide,
    pub contracts: f64,
    pub contract_value_quote: f64,
    pub entry_price: f64,
    pub exit_price: f64,
    pub entry_fee_rate: f64,
    pub exit_fee_rate: f64,
    pub funding_rate: f64,
    pub funding_mark_price: f64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct InverseFuturesCashflows {
    /// Realized trading P&L, settled in the base asset.
    pub realized_pnl_base: f64,
    /// Entry and exit commissions, settled in the base asset.
    pub fees_base: f64,
    /// Funding cash flow; negative means paid by the position.
    pub funding_base: f64,
    /// Net cash flow converted to quote currency at the funding mark.
    pub net_quote_at_funding_mark: f64,
}

/// Calculates inverse-contract P&L using the reciprocal-price settlement
/// formula. This is a pure accounting primitive; callers must supply the
/// exchange's verified contract face value and settlement convention.
pub fn inverse_futures_cashflows(
    input: InverseFuturesCashflowInput,
) -> Result<InverseFuturesCashflows, DerivativesError> {
    let values = [
        input.contracts, input.contract_value_quote, input.entry_price, input.exit_price,
        input.entry_fee_rate, input.exit_fee_rate, input.funding_rate, input.funding_mark_price,
    ];
    if !finite(&values) { return Err(DerivativesError::NonFinite); }
    if input.contracts <= 0.0 || input.contract_value_quote <= 0.0
        || input.entry_price <= 0.0 || input.exit_price <= 0.0
        || input.funding_mark_price <= 0.0 {
        return Err(DerivativesError::NonPositiveInput);
    }
    if input.entry_fee_rate < 0.0 || input.exit_fee_rate < 0.0
        || input.entry_fee_rate >= 1.0 || input.exit_fee_rate >= 1.0
        || input.funding_rate.abs() > 1.0 {
        return Err(DerivativesError::InvalidParameter);
    }
    let direction = match input.side { FuturesSide::Long => 1.0, FuturesSide::Short => -1.0 };
    let face_value = input.contracts * input.contract_value_quote;
    let realized_pnl_base = direction * face_value
        * (1.0 / input.entry_price - 1.0 / input.exit_price);
    let fees_base = face_value * (
        input.entry_fee_rate / input.entry_price
        + input.exit_fee_rate / input.exit_price
    );
    let funding_base = -direction * face_value * input.funding_rate / input.funding_mark_price;
    let net_base = realized_pnl_base - fees_base + funding_base;
    let net_quote_at_funding_mark = net_base * input.funding_mark_price;
    if !finite(&[realized_pnl_base, fees_base, funding_base, net_quote_at_funding_mark]) {
        return Err(DerivativesError::NonFinite);
    }
    Ok(InverseFuturesCashflows {
        realized_pnl_base, fees_base, funding_base, net_quote_at_funding_mark,
    })
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ForwardInput { pub spot:f64,pub risk_free_rate:f64,pub dividend_yield:f64,pub time_years:f64 }
pub fn forward_value(i:ForwardInput)->Result<f64,DerivativesError>{
    futures_fair_value(FuturesFairValueInput{spot:i.spot,risk_free_rate:i.risk_free_rate,dividend_yield:i.dividend_yield,time_years:i.time_years,storage_cost_rate:0.0})
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SwapInput { pub notional:f64,pub fixed_rate:f64,pub discount_factors:[f64;16],pub accrual_fractions:[f64;16],pub periods:usize }
pub fn payer_swap_npv(i:SwapInput)->Result<f64,DerivativesError>{
    if i.periods==0||i.periods>16||!finite(&[i.notional,i.fixed_rate])||i.notional<=0.0{return Err(DerivativesError::InvalidParameter)}
    let mut pv_fixed=0.0;
    for n in 0..i.periods {let df=i.discount_factors[n];let a=i.accrual_fractions[n];if !df.is_finite()||!a.is_finite()||df<=0.0||df>1.5||a<=0.0||a>2.0{return Err(DerivativesError::InvalidParameter)} pv_fixed+=df*a*i.fixed_rate;}
    // Floating leg is represented by par-reset identity: 1 - final discount factor.
    let npv = i.notional*((1.0-i.discount_factors[i.periods-1])-pv_fixed);
    if !npv.is_finite() { return Err(DerivativesError::NonFinite); }
    Ok(npv)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(kind: OptionKind) -> BlackScholesInput {
        BlackScholesInput {
            kind, spot: 100.0, strike: 100.0, time_years: 1.0,
            risk_free_rate: 0.05, dividend_yield: 0.0, volatility: 0.2, multiplier: 1.0,
        }
    }

    #[test]
    fn textbook_call_put_parity_and_reference_greeks() {
        let call = black_scholes(option(OptionKind::Call)).unwrap();
        let put = black_scholes(option(OptionKind::Put)).unwrap();
        assert!((call.theoretical_price - 10.4506).abs() < 0.002);
        assert!((put.theoretical_price - 5.5735).abs() < 0.002);
        assert!((call.theoretical_price - put.theoretical_price - (100.0 - 100.0 * (-0.05f64).exp())).abs() < 0.002);
        assert!((call.delta - 0.63683).abs() < 0.0001);
        assert!((put.delta - (-0.36317)).abs() < 0.0001);
        assert!((call.gamma - 0.018762).abs() < 0.00002);
        assert!((call.vega_per_vol_point - 0.37524).abs() < 0.0002);
        assert!((call.theta_per_day - (-0.01757)).abs() < 0.0001);
        assert!((call.rho_per_rate_point - 0.53232).abs() < 0.0002);
    }

    #[test]
    fn call_and_put_greeks_match_central_finite_differences() {
        for kind in [OptionKind::Call, OptionKind::Put] {
            let input = option(kind);
            let base = black_scholes(input).unwrap();

            let spot_step = 0.05;
            let spot_up = black_scholes(BlackScholesInput { spot: input.spot + spot_step, ..input }).unwrap().theoretical_price;
            let spot_down = black_scholes(BlackScholesInput { spot: input.spot - spot_step, ..input }).unwrap().theoretical_price;
            let delta_fd = (spot_up - spot_down) / (2.0 * spot_step);
            let gamma_fd = (spot_up - 2.0 * base.theoretical_price + spot_down) / spot_step.powi(2);
            assert!((delta_fd - base.delta).abs() < 0.00002, "{kind:?} delta: {delta_fd} vs {}", base.delta);
            assert!((gamma_fd - base.gamma).abs() < 0.00002, "{kind:?} gamma: {gamma_fd} vs {}", base.gamma);

            let volatility_step = 0.01;
            let vol_up = black_scholes(BlackScholesInput { volatility: input.volatility + volatility_step, ..input }).unwrap().theoretical_price;
            let vol_down = black_scholes(BlackScholesInput { volatility: input.volatility - volatility_step, ..input }).unwrap().theoretical_price;
            let vega_fd = (vol_up - vol_down) / 2.0;
            assert!((vega_fd - base.vega_per_vol_point).abs() < 0.0002, "{kind:?} vega: {vega_fd} vs {}", base.vega_per_vol_point);

            let day = 1.0 / 365.0;
            let one_day_less = black_scholes(BlackScholesInput { time_years: input.time_years - day, ..input }).unwrap().theoretical_price;
            let theta_fd = one_day_less - base.theoretical_price;
            assert!((theta_fd - base.theta_per_day).abs() < 0.0002, "{kind:?} theta: {theta_fd} vs {}", base.theta_per_day);

            let rate_step = 0.01;
            let rate_up = black_scholes(BlackScholesInput { risk_free_rate: input.risk_free_rate + rate_step, ..input }).unwrap().theoretical_price;
            let rate_down = black_scholes(BlackScholesInput { risk_free_rate: input.risk_free_rate - rate_step, ..input }).unwrap().theoretical_price;
            let rho_fd = (rate_up - rate_down) / 2.0;
            assert!((rho_fd - base.rho_per_rate_point).abs() < 0.0002, "{kind:?} rho: {rho_fd} vs {}", base.rho_per_rate_point);
        }
    }

    #[test]
    fn contract_multiplier_scales_price_and_all_greeks() {
        let base = black_scholes(option(OptionKind::Call)).unwrap();
        let scaled = black_scholes(BlackScholesInput { multiplier: 100.0, ..option(OptionKind::Call) }).unwrap();
        assert!((scaled.theoretical_price - base.theoretical_price * 100.0).abs() < 1e-8);
        assert!((scaled.delta - base.delta * 100.0).abs() < 1e-8);
        assert!((scaled.gamma - base.gamma * 100.0).abs() < 1e-8);
        assert!((scaled.vega_per_vol_point - base.vega_per_vol_point * 100.0).abs() < 1e-8);
        assert!((scaled.theta_per_day - base.theta_per_day * 100.0).abs() < 1e-8);
        assert!((scaled.rho_per_rate_point - base.rho_per_rate_point * 100.0).abs() < 1e-8);
    }

    #[test]
    fn rejects_non_finite_expired_and_invalid_option_inputs() {
        assert_eq!(black_scholes(BlackScholesInput { spot: f64::NAN, ..option(OptionKind::Call) }).unwrap_err(), DerivativesError::NonFinite);
        assert_eq!(black_scholes(BlackScholesInput { time_years: 0.0, ..option(OptionKind::Call) }).unwrap_err(), DerivativesError::NonPositiveInput);
        assert_eq!(black_scholes(BlackScholesInput { multiplier: 0.0, ..option(OptionKind::Call) }).unwrap_err(), DerivativesError::InvalidMultiplier);
        assert_eq!(black_scholes(BlackScholesInput { volatility: 11.0, ..option(OptionKind::Call) }).unwrap_err(), DerivativesError::InvalidParameter);
        assert_eq!(black_scholes(BlackScholesInput { risk_free_rate: -1.0, ..option(OptionKind::Call) }).unwrap_err(), DerivativesError::InvalidParameter);
    }

    #[test]
    fn inverse_futures_settle_pnl_fees_and_funding_in_base_asset() {
        let long = inverse_futures_cashflows(InverseFuturesCashflowInput {
            side: FuturesSide::Long, contracts: 1.0, contract_value_quote: 100.0,
            entry_price: 50_000.0, exit_price: 60_000.0,
            entry_fee_rate: 0.0005, exit_fee_rate: 0.0005,
            funding_rate: 0.01, funding_mark_price: 50_000.0,
        }).unwrap();
        let expected_pnl = 100.0 * (1.0 / 50_000.0 - 1.0 / 60_000.0);
        assert!((long.realized_pnl_base - expected_pnl).abs() < 1e-12);
        assert!(long.fees_base > 0.0);
        assert!(long.funding_base < 0.0);
        assert!((long.net_quote_at_funding_mark
            - (long.realized_pnl_base - long.fees_base + long.funding_base) * 50_000.0).abs() < 1e-10);

        let short = inverse_futures_cashflows(InverseFuturesCashflowInput {
            side: FuturesSide::Short, contracts: 1.0, contract_value_quote: 100.0,
            entry_price: 50_000.0, exit_price: 60_000.0,
            entry_fee_rate: 0.0, exit_fee_rate: 0.0,
            funding_rate: 0.01, funding_mark_price: 50_000.0,
        }).unwrap();
        assert!(short.realized_pnl_base < 0.0);
        assert!(short.funding_base > 0.0);
    }

    #[test]
    fn inverse_futures_cashflows_reject_invalid_contract_inputs() {
        let input = InverseFuturesCashflowInput {
            side: FuturesSide::Long, contracts: 1.0, contract_value_quote: 100.0,
            entry_price: 50_000.0, exit_price: 60_000.0,
            entry_fee_rate: 0.0005, exit_fee_rate: 0.0005,
            funding_rate: 0.01, funding_mark_price: 50_000.0,
        };
        assert_eq!(inverse_futures_cashflows(InverseFuturesCashflowInput {
            contract_value_quote: 0.0, ..input
        }).unwrap_err(), DerivativesError::NonPositiveInput);
        assert_eq!(inverse_futures_cashflows(InverseFuturesCashflowInput {
            entry_price: f64::NAN, ..input
        }).unwrap_err(), DerivativesError::NonFinite);
        assert_eq!(inverse_futures_cashflows(InverseFuturesCashflowInput {
            entry_fee_rate: -0.01, ..input
        }).unwrap_err(), DerivativesError::InvalidParameter);
    }

    #[test]
    fn forward_and_future_values_apply_carry_and_storage_cost() {
        let forward = forward_value(ForwardInput { spot: 100.0, risk_free_rate: 0.05, dividend_yield: 0.02, time_years: 1.0 }).unwrap();
        let future = futures_fair_value(FuturesFairValueInput {
            spot: 100.0, risk_free_rate: 0.05, dividend_yield: 0.02, time_years: 1.0, storage_cost_rate: 0.01,
        }).unwrap();
        assert!((forward - 103.04545).abs() < 0.001);
        assert!(future > forward);
        assert_eq!(futures_fair_value(FuturesFairValueInput {
            spot: 100.0, risk_free_rate: 0.05, dividend_yield: 0.02, time_years: -1.0, storage_cost_rate: 0.0,
        }).unwrap_err(), DerivativesError::NonPositiveInput);
        assert_eq!(futures_fair_value(FuturesFairValueInput {
            spot: 100.0, risk_free_rate: 0.05, dividend_yield: 0.02, time_years: 1.0, storage_cost_rate: -0.01,
        }).unwrap_err(), DerivativesError::InvalidParameter);
    }

    #[test]
    fn payer_swap_npv_uses_discounted_fixed_leg_and_supports_negative_rates() {
        let input = SwapInput {
            notional: 1_000_000.0,
            fixed_rate: 0.04,
            discount_factors: [0.96, 0.92, 0.88, 0.84, 0.80, 0.76, 0.72, 0.68, 0.64, 0.60, 0.56, 0.52, 0.48, 0.44, 0.40, 0.36],
            accrual_fractions: [1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            periods: 3,
        };
        let npv = payer_swap_npv(input).unwrap();
        assert!((npv - 9_600.0).abs() < 1e-6);
        let par_rate = (1.0 - 0.88) / (0.96 + 0.92 + 0.88);
        assert!(payer_swap_npv(SwapInput { fixed_rate: par_rate, ..input }).unwrap().abs() < 1e-6);
        assert!(payer_swap_npv(SwapInput { fixed_rate: -0.001, ..input }).unwrap().is_finite());
    }

    #[test]
    fn rejects_invalid_swap_curve_and_periods() {
        let input = SwapInput {
            notional: 1_000_000.0, fixed_rate: 0.04,
            discount_factors: [0.96; 16], accrual_fractions: [1.0; 16], periods: 3,
        };
        assert_eq!(payer_swap_npv(SwapInput { periods: 0, ..input }).unwrap_err(), DerivativesError::InvalidParameter);
        assert_eq!(payer_swap_npv(SwapInput { periods: 17, ..input }).unwrap_err(), DerivativesError::InvalidParameter);
        assert_eq!(payer_swap_npv(SwapInput { discount_factors: [0.96, 0.96, 2.0, 0.96, 0.96, 0.96, 0.96, 0.96, 0.96, 0.96, 0.96, 0.96, 0.96, 0.96, 0.96, 0.96], ..input }).unwrap_err(), DerivativesError::InvalidParameter);
        assert_eq!(payer_swap_npv(SwapInput { accrual_fractions: [1.0, 1.0, 2.1, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0], ..input }).unwrap_err(), DerivativesError::InvalidParameter);
    }
}


/// Isolated-margin state for an inverse (coin-margined) perpetual position.
/// Wallet balance and all outputs are denominated in the settlement coin.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct InverseMarginInput {
    pub side: FuturesSide,
    pub contracts: f64,
    pub contract_value_quote: f64,
    pub entry_price: f64,
    pub mark_price: f64,
    pub wallet_balance_base: f64,
    pub leverage: f64,
    pub maintenance_margin_rate: f64,
    pub estimated_close_fee_rate: f64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct InverseMarginState {
    pub position_notional_quote: f64,
    pub initial_margin_base: f64,
    pub unrealized_pnl_base: f64,
    pub maintenance_margin_base: f64,
    pub estimated_close_fee_base: f64,
    pub margin_equity_base: f64,
    pub liquidation_price: f64,
    pub margin_ratio: f64,
    pub liquidation_distance_pct: f64,
}

/// Evaluate inverse-contract isolated margin using the reciprocal-price P&L
/// and settlement-coin collateral model. This is a deterministic research
/// primitive, not an exchange liquidation guarantee: callers must supply the
/// venue's actual maintenance tier and fee schedule for the instrument.
pub fn inverse_isolated_margin(input: InverseMarginInput) -> Result<InverseMarginState, DerivativesError> {
    let values = [
        input.contracts, input.contract_value_quote, input.entry_price, input.mark_price,
        input.wallet_balance_base, input.leverage, input.maintenance_margin_rate,
        input.estimated_close_fee_rate,
    ];
    if !finite(&values) { return Err(DerivativesError::NonFinite); }
    if input.contracts <= 0.0 || input.contract_value_quote <= 0.0
        || input.entry_price <= 0.0 || input.mark_price <= 0.0
        || input.wallet_balance_base <= 0.0 || input.leverage < 1.0 {
        return Err(DerivativesError::NonPositiveInput);
    }
    if input.maintenance_margin_rate < 0.0 || input.maintenance_margin_rate >= 1.0
        || input.estimated_close_fee_rate < 0.0 || input.estimated_close_fee_rate >= 1.0 {
        return Err(DerivativesError::InvalidParameter);
    }

    let direction = match input.side { FuturesSide::Long => 1.0, FuturesSide::Short => -1.0 };
    let face_value = input.contracts * input.contract_value_quote;
    let position_notional_quote = face_value;
    let initial_margin_base = face_value / (input.entry_price * input.leverage);
    if input.wallet_balance_base + 1e-15 < initial_margin_base {
        return Err(DerivativesError::InvalidParameter);
    }
    let unrealized_pnl_base = direction * face_value
        * (1.0 / input.entry_price - 1.0 / input.mark_price);
    let maintenance_margin_base = face_value * input.maintenance_margin_rate / input.mark_price;
    let estimated_close_fee_base = face_value * input.estimated_close_fee_rate / input.mark_price;
    let margin_equity_base = input.wallet_balance_base + unrealized_pnl_base;
    let (numerator, denominator) = match input.side {
        FuturesSide::Long => (
            face_value * (1.0 + input.estimated_close_fee_rate + input.maintenance_margin_rate),
            input.wallet_balance_base + face_value / input.entry_price,
        ),
        FuturesSide::Short => (
            face_value * (1.0 - input.estimated_close_fee_rate - input.maintenance_margin_rate),
            face_value / input.entry_price - input.wallet_balance_base,
        ),
    };
    if denominator <= 0.0 || numerator <= 0.0 {
        return Err(DerivativesError::InvalidParameter);
    }
    let liquidation_price = numerator / denominator;
    let required = maintenance_margin_base + estimated_close_fee_base;
    // Keep serialized reports finite even after equity is exhausted. MAX is an
    // explicit sentinel for an insolvent position, not a valid margin ratio.
    let margin_ratio = if margin_equity_base > 0.0 {
        required / margin_equity_base
    } else {
        f64::MAX
    };
    let liquidation_distance_pct = match input.side {
        FuturesSide::Long => (input.mark_price - liquidation_price) / input.mark_price * 100.0,
        FuturesSide::Short => (liquidation_price - input.mark_price) / input.mark_price * 100.0,
    };
    if !finite(&[
        position_notional_quote, initial_margin_base, unrealized_pnl_base,
        maintenance_margin_base, estimated_close_fee_base, margin_equity_base,
        liquidation_price, margin_ratio, liquidation_distance_pct,
    ]) {
        return Err(DerivativesError::NonFinite);
    }
    Ok(InverseMarginState {
        position_notional_quote, initial_margin_base, unrealized_pnl_base,
        maintenance_margin_base, estimated_close_fee_base, margin_equity_base,
        liquidation_price, margin_ratio, liquidation_distance_pct,
    })
}


#[cfg(test)]
mod inverse_margin_tests {
    use super::*;

    fn input(side: FuturesSide) -> InverseMarginInput {
        InverseMarginInput {
            side, contracts: 100.0, contract_value_quote: 1.0,
            entry_price: 50_000.0, mark_price: 50_000.0,
            wallet_balance_base: 0.00025, leverage: 10.0,
            maintenance_margin_rate: 0.005, estimated_close_fee_rate: 0.0005,
        }
    }

    #[test]
    fn inverse_isolated_margin_computes_coin_collateral_and_long_liquidation() {
        let state = inverse_isolated_margin(input(FuturesSide::Long)).unwrap();
        assert!((state.position_notional_quote - 100.0).abs() < 1e-12);
        assert!((state.initial_margin_base - 0.0002).abs() < 1e-12);
        assert!((state.unrealized_pnl_base).abs() < 1e-12);
        assert!((state.maintenance_margin_base - 0.00001).abs() < 1e-12);
        assert!(state.liquidation_price < 50_000.0);
        assert!(state.liquidation_distance_pct > 0.0);
    }

    #[test]
    fn inverse_isolated_margin_computes_short_liquidation_above_entry() {
        let state = inverse_isolated_margin(input(FuturesSide::Short)).unwrap();
        assert!(state.liquidation_price > 50_000.0);
        assert!(state.liquidation_distance_pct > 0.0);
    }

    #[test]
    fn inverse_margin_tracks_profit_loss_in_settlement_coin() {
        let long_profit = inverse_isolated_margin(InverseMarginInput {
            mark_price: 60_000.0, ..input(FuturesSide::Long)
        }).unwrap();
        let short_loss = inverse_isolated_margin(InverseMarginInput {
            mark_price: 60_000.0,
            wallet_balance_base: 0.001,
            ..input(FuturesSide::Short)
        }).unwrap();
        assert!(long_profit.unrealized_pnl_base > 0.0);
        assert!(short_loss.unrealized_pnl_base < 0.0);
    }

    #[test]
    fn inverse_margin_reports_finite_insolvency_ratio() {
        let state = inverse_isolated_margin(InverseMarginInput {
            mark_price: 100_000.0,
            wallet_balance_base: 0.00025,
            ..input(FuturesSide::Short)
        }).unwrap();
        assert!(state.margin_equity_base < 0.0);
        assert_eq!(state.margin_ratio, f64::MAX);
        assert!(state.margin_ratio.is_finite());
    }

    #[test]
    fn inverse_margin_rejects_invalid_inputs() {
        assert_eq!(
            inverse_isolated_margin(InverseMarginInput {
                leverage: 0.0, ..input(FuturesSide::Long)
            }).unwrap_err(),
            DerivativesError::NonPositiveInput
        );
        assert_eq!(
            inverse_isolated_margin(InverseMarginInput {
                maintenance_margin_rate: 1.0, ..input(FuturesSide::Long)
            }).unwrap_err(),
            DerivativesError::InvalidParameter
        );
        assert_eq!(
            inverse_isolated_margin(InverseMarginInput {
                wallet_balance_base: 0.00001, ..input(FuturesSide::Long)
            }).unwrap_err(),
            DerivativesError::InvalidParameter
        );
        assert_eq!(
            inverse_isolated_margin(InverseMarginInput {
                mark_price: f64::NAN, ..input(FuturesSide::Long)
            }).unwrap_err(),
            DerivativesError::NonFinite
        );
    }
}


#[cfg(test)]
mod inverse_cashflow_tests {
    use super::*;

    fn cashflow(side: FuturesSide, exit_price: f64, funding_rate: f64) -> InverseFuturesCashflowInput {
        InverseFuturesCashflowInput {
            side, contracts: 100.0, contract_value_quote: 100.0,
            entry_price: 50_000.0, exit_price,
            entry_fee_rate: 0.0004, exit_fee_rate: 0.0004,
            funding_rate, funding_mark_price: 55_000.0,
        }
    }

    #[test]
    fn inverse_long_profit_and_fees_settle_in_base_asset() {
        let result = inverse_futures_cashflows(cashflow(FuturesSide::Long, 60_000.0, 0.01)).unwrap();
        let expected_pnl = 10_000.0 * (1.0 / 50_000.0 - 1.0 / 60_000.0);
        let expected_fees = 10_000.0 * (0.0004 / 50_000.0 + 0.0004 / 60_000.0);
        let expected_funding = -10_000.0 * 0.01 / 55_000.0;
        assert!((result.realized_pnl_base - expected_pnl).abs() < 1e-12);
        assert!((result.fees_base - expected_fees).abs() < 1e-12);
        assert!((result.funding_base - expected_funding).abs() < 1e-12);
        assert!((result.net_quote_at_funding_mark
            - (result.realized_pnl_base - result.fees_base + result.funding_base) * 55_000.0).abs() < 1e-9);
    }

    #[test]
    fn inverse_funding_cashflow_sign_tracks_position_and_rate() {
        // Funding is transferred from longs to shorts for a positive rate,
        // and from shorts to longs for a negative rate.
        let long_negative = inverse_futures_cashflows(
            cashflow(FuturesSide::Long, 40_000.0, -0.01)
        ).unwrap();
        let short_negative = inverse_futures_cashflows(
            cashflow(FuturesSide::Short, 40_000.0, -0.01)
        ).unwrap();
        let long_positive = inverse_futures_cashflows(
            cashflow(FuturesSide::Long, 40_000.0, 0.01)
        ).unwrap();
        let short_positive = inverse_futures_cashflows(
            cashflow(FuturesSide::Short, 40_000.0, 0.01)
        ).unwrap();

        assert!(long_negative.funding_base > 0.0);
        assert!(short_negative.funding_base < 0.0);
        assert!(long_positive.funding_base < 0.0);
        assert!(short_positive.funding_base > 0.0);
        assert!(short_negative.realized_pnl_base > 0.0);
        assert!(short_negative.fees_base > 0.0);
    }

    #[test]
    fn inverse_cashflows_reject_non_finite_and_invalid_rates() {
        assert_eq!(
            inverse_futures_cashflows(InverseFuturesCashflowInput {
                exit_price: f64::NAN, ..cashflow(FuturesSide::Long, 60_000.0, 0.01)
            }).unwrap_err(),
            DerivativesError::NonFinite
        );
        assert_eq!(
            inverse_futures_cashflows(InverseFuturesCashflowInput {
                entry_fee_rate: -0.01, ..cashflow(FuturesSide::Long, 60_000.0, 0.01)
            }).unwrap_err(),
            DerivativesError::InvalidParameter
        );
    }
}


/// Isolated-margin state for a linear (quote-margined) perpetual position.
/// Collateral, P&L, fees and maintenance margin are denominated in quote asset.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct LinearMarginInput {
    pub side: FuturesSide,
    pub quantity_base: f64,
    pub entry_price: f64,
    pub mark_price: f64,
    pub wallet_balance_quote: f64,
    pub leverage: f64,
    pub maintenance_margin_rate: f64,
    pub estimated_close_fee_rate: f64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct LinearMarginState {
    pub position_notional_quote: f64,
    pub initial_margin_quote: f64,
    pub unrealized_pnl_quote: f64,
    pub maintenance_margin_quote: f64,
    pub estimated_close_fee_quote: f64,
    pub margin_equity_quote: f64,
    pub liquidation_price: f64,
    pub margin_ratio: f64,
    pub liquidation_distance_pct: f64,
}

/// Evaluate a linear perpetual's isolated-margin mechanics. The caller must
/// provide the exchange's actual maintenance tier and fee schedule.
pub fn linear_isolated_margin(input: LinearMarginInput) -> Result<LinearMarginState, DerivativesError> {
    let values = [
        input.quantity_base, input.entry_price, input.mark_price,
        input.wallet_balance_quote, input.leverage,
        input.maintenance_margin_rate, input.estimated_close_fee_rate,
    ];
    if !finite(&values) { return Err(DerivativesError::NonFinite); }
    if input.quantity_base <= 0.0 || input.entry_price <= 0.0
        || input.mark_price <= 0.0 || input.wallet_balance_quote <= 0.0
        || input.leverage < 1.0 {
        return Err(DerivativesError::NonPositiveInput);
    }
    if input.maintenance_margin_rate < 0.0 || input.maintenance_margin_rate >= 1.0
        || input.estimated_close_fee_rate < 0.0 || input.estimated_close_fee_rate >= 1.0 {
        return Err(DerivativesError::InvalidParameter);
    }

    let direction = match input.side { FuturesSide::Long => 1.0, FuturesSide::Short => -1.0 };
    let position_notional_quote = input.quantity_base * input.mark_price;
    let initial_margin_quote = input.quantity_base * input.entry_price / input.leverage;
    if input.wallet_balance_quote + 1e-12 < initial_margin_quote {
        return Err(DerivativesError::InvalidParameter);
    }
    let unrealized_pnl_quote = direction * input.quantity_base * (input.mark_price - input.entry_price);
    let maintenance_margin_quote = position_notional_quote * input.maintenance_margin_rate;
    let estimated_close_fee_quote = position_notional_quote * input.estimated_close_fee_rate;
    let margin_equity_quote = input.wallet_balance_quote + unrealized_pnl_quote;
    let liquidation_price = match input.side {
        FuturesSide::Long => {
            (input.quantity_base * input.entry_price - input.wallet_balance_quote)
                / (input.quantity_base * (1.0 - input.maintenance_margin_rate - input.estimated_close_fee_rate))
        }
        FuturesSide::Short => {
            (input.wallet_balance_quote + input.quantity_base * input.entry_price)
                / (input.quantity_base * (1.0 + input.maintenance_margin_rate + input.estimated_close_fee_rate))
        }
    };
    if !liquidation_price.is_finite() || liquidation_price <= 0.0 {
        return Err(DerivativesError::InvalidParameter);
    }
    let required = maintenance_margin_quote + estimated_close_fee_quote;
    let margin_ratio = if margin_equity_quote > 0.0 {
        required / margin_equity_quote
    } else {
        f64::MAX
    };
    let liquidation_distance_pct = match input.side {
        FuturesSide::Long => (input.mark_price - liquidation_price) / input.mark_price * 100.0,
        FuturesSide::Short => (liquidation_price - input.mark_price) / input.mark_price * 100.0,
    };
    if !finite(&[
        position_notional_quote, initial_margin_quote, unrealized_pnl_quote,
        maintenance_margin_quote, estimated_close_fee_quote, margin_equity_quote,
        margin_ratio, liquidation_distance_pct,
    ]) {
        return Err(DerivativesError::NonFinite);
    }
    Ok(LinearMarginState {
        position_notional_quote, initial_margin_quote, unrealized_pnl_quote,
        maintenance_margin_quote, estimated_close_fee_quote, margin_equity_quote,
        liquidation_price, margin_ratio, liquidation_distance_pct,
    })
}

#[cfg(test)]
mod linear_margin_tests {
    use super::*;

    fn input(side: FuturesSide) -> LinearMarginInput {
        LinearMarginInput {
            side, quantity_base: 0.1, entry_price: 50_000.0, mark_price: 50_000.0,
            wallet_balance_quote: 500.0, leverage: 10.0,
            maintenance_margin_rate: 0.005, estimated_close_fee_rate: 0.0005,
        }
    }

    #[test]
    fn linear_long_and_short_liquidation_prices_are_on_correct_sides() {
        let long = linear_isolated_margin(input(FuturesSide::Long)).unwrap();
        let short = linear_isolated_margin(input(FuturesSide::Short)).unwrap();
        assert!((long.initial_margin_quote - 500.0).abs() < 1e-9);
        assert!(long.liquidation_price < 50_000.0);
        assert!(short.liquidation_price > 50_000.0);
        assert!(long.liquidation_distance_pct > 0.0);
        assert!(short.liquidation_distance_pct > 0.0);
    }

    #[test]
    fn linear_margin_marks_long_profit_and_short_loss() {
        let long = linear_isolated_margin(LinearMarginInput {
            mark_price: 60_000.0, ..input(FuturesSide::Long)
        }).unwrap();
        let short = linear_isolated_margin(LinearMarginInput {
            mark_price: 60_000.0, ..input(FuturesSide::Short)
        }).unwrap();
        assert!(long.unrealized_pnl_quote > 0.0);
        assert!(short.unrealized_pnl_quote < 0.0);
    }

    #[test]
    fn linear_margin_rejects_underfunded_and_invalid_parameters() {
        assert_eq!(
            linear_isolated_margin(LinearMarginInput {
                wallet_balance_quote: 10.0, ..input(FuturesSide::Long)
            }).unwrap_err(),
            DerivativesError::InvalidParameter
        );
        assert_eq!(
            linear_isolated_margin(LinearMarginInput {
                maintenance_margin_rate: 1.0, ..input(FuturesSide::Long)
            }).unwrap_err(),
            DerivativesError::InvalidParameter
        );
    }
}
