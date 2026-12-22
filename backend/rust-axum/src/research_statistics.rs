//! Deterministic statistical inference for chronological out-of-sample fold returns.
//! Fold observations are deliberately kept as the sampling unit: this module does
//! not pretend irregular market ticks are independent return observations.
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[cfg(test)]
pub(crate) struct ResearchInference {
    pub(crate) observations: usize,
    pub(crate) mean_fold_return_pct: Option<f64>,
    pub(crate) bootstrap_mean_ci_95_pct: Option<[f64; 2]>,
    pub(crate) bootstrap_iterations: usize,
    pub(crate) bootstrap_block_length: usize,
    pub(crate) observed_sharpe: Option<f64>,
    pub(crate) probabilistic_sharpe: Option<f64>,
    pub(crate) multiple_testing_trials: usize,
    pub(crate) bonferroni_adjusted_psr: Option<f64>,
    pub(crate) inference_method: &'static str,
    pub(crate) caveats: Vec<&'static str>,
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

#[cfg(test)]
fn normal_cdf(value: f64) -> f64 {
    // Abramowitz-Stegun 7.1.26; absolute error is below 8e-8.
    let x = value.abs();
    let t = 1.0 / (1.0 + 0.231_641_9 * x);
    let density = (-0.5 * x * x).exp() / (2.0 * std::f64::consts::PI).sqrt();
    let tail = density * t * (0.319_381_530
        + t * (-0.356_563_782
        + t * (1.781_477_937
        + t * (-1.821_255_978 + t * 1.330_274_429))));
    if value >= 0.0 { 1.0 - tail } else { tail }
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
fn bootstrap_mean_ci(values: &[f64], iterations: usize, seed: u64) -> [f64; 2] {
    let n = values.len();
    let block = (n as f64).sqrt().ceil() as usize;
    let mut state = seed;
    let mut samples = Vec::with_capacity(iterations);
    let mut draw = Vec::with_capacity(n);
    for _ in 0..iterations {
        draw.clear();
        while draw.len() < n {
            let start = (splitmix64(&mut state) as usize) % n;
            for offset in 0..block {
                if draw.len() == n { break; }
                draw.push(values[(start + offset) % n]);
            }
        }
        samples.push(mean(&draw));
    }
    samples.sort_by(f64::total_cmp);
    let lower = ((iterations as f64 * 0.025).floor() as usize).min(iterations - 1);
    let upper = ((iterations as f64 * 0.975).floor() as usize).min(iterations - 1);
    [samples[lower], samples[upper]]
}

/// Calculate fold-level inference. The number of tried configurations is used
/// for conservative Bonferroni family-wise error control.
#[cfg(test)]
pub(crate) fn infer_fold_returns(values: &[f64], trials: usize, iterations: usize, seed: u64)
    -> ResearchInference
{
    let valid: Vec<f64> = values.iter().copied().filter(|value| value.is_finite()).collect();
    let n = valid.len();
    let trials = trials.max(1);
    let mut result = ResearchInference {
        observations: n,
        mean_fold_return_pct: None,
        bootstrap_mean_ci_95_pct: None,
        bootstrap_iterations: 0,
        bootstrap_block_length: 0,
        observed_sharpe: None,
        probabilistic_sharpe: None,
        multiple_testing_trials: trials,
        bonferroni_adjusted_psr: None,
        inference_method: "circular_moving_block_bootstrap_and_bonferroni_adjusted_probabilistic_sharpe",
        caveats: vec![
            "Fold returns are the observations; inference is weak when there are few chronological folds.",
            "Bonferroni-adjusted PSR controls family-wise false positives conservatively; it is not a Deflated Sharpe Ratio estimate.",
            "Bootstrap intervals quantify sampling uncertainty and do not establish future profitability.",
        ],
    };
    if n == 0 { return result; }
    let average = mean(&valid);
    result.mean_fold_return_pct = Some(average);
    if n < 3 { return result; }

    let variance = valid.iter().map(|value| (value - average).powi(2)).sum::<f64>() / (n - 1) as f64;
    let std_dev = variance.sqrt();
    if std_dev > f64::EPSILON && std_dev.is_finite() {
        let sharpe = average / std_dev;
        result.observed_sharpe = Some(sharpe);
        let m2 = valid.iter().map(|value| (value - average).powi(2)).sum::<f64>() / n as f64;
        let m3 = valid.iter().map(|value| (value - average).powi(3)).sum::<f64>() / n as f64;
        let m4 = valid.iter().map(|value| (value - average).powi(4)).sum::<f64>() / n as f64;
        if m2 > f64::EPSILON {
            let skew = m3 / m2.powf(1.5);
            let kurtosis = m4 / m2.powi(2);
            let denominator = 1.0 - skew * sharpe + ((kurtosis - 1.0) / 4.0) * sharpe.powi(2);
            if denominator > f64::EPSILON && denominator.is_finite() {
                let z = sharpe * ((n - 1) as f64).sqrt() / denominator.sqrt();
                let psr = normal_cdf(z);
                let raw_p = (1.0 - psr).clamp(0.0, 1.0);
                result.probabilistic_sharpe = Some(psr);
                result.bonferroni_adjusted_psr = Some((1.0 - (raw_p * trials as f64).min(1.0)).clamp(0.0, 1.0));
            }
        }
    }

    let iterations = iterations.clamp(1_000, 50_000);
    result.bootstrap_mean_ci_95_pct = Some(bootstrap_mean_ci(&valid, iterations, seed));
    result.bootstrap_iterations = iterations;
    result.bootstrap_block_length = (n as f64).sqrt().ceil() as usize;
    result
}


#[derive(Debug,Clone,Serialize)]
pub(crate) struct ExecutionBootstrapIntervals{
 pub return_ci_95_pct:Option<[f64;2]>,
 pub sharpe_ci_95:Option<[f64;2]>,
 pub win_rate_ci_95_pct:Option<[f64;2]>,
 pub iterations:usize,pub block_length:usize,pub seed:u64,
}
fn percentile_interval(mut values:Vec<f64>)->Option<[f64;2]>{
 if values.is_empty(){return None}
 values.sort_by(f64::total_cmp);
 let low=((values.len() as f64*0.025).floor() as usize).min(values.len()-1);
 let high=((values.len() as f64*0.975).floor() as usize).min(values.len()-1);
 Some([values[low],values[high]])
}
fn circular_block_sample(values:&[f64],block:usize,state:&mut u64)->Vec<f64>{
 let mut sample=Vec::with_capacity(values.len());
 while sample.len()<values.len(){
  let start=(splitmix64(state) as usize)%values.len();
  for offset in 0..block{
   if sample.len()==values.len(){break}
   sample.push(values[(start+offset)%values.len()]);
  }
 }
 sample
}
/// Seeded circular moving-block bootstrap for equity returns, Sharpe, and trade win rate.
pub(crate) fn bootstrap_execution_metrics(
 returns:&[f64],trade_pnls:&[f64],iterations:usize,seed:u64,
)->ExecutionBootstrapIntervals{
 let returns=returns.iter().copied().filter(|v|v.is_finite()).collect::<Vec<_>>();
 let trades=trade_pnls.iter().copied().filter(|v|v.is_finite()).collect::<Vec<_>>();
 let iterations=iterations.clamp(1_000,50_000);
 let return_block=(returns.len() as f64).sqrt().ceil().max(1.0) as usize;
 let trade_block=(trades.len() as f64).sqrt().ceil().max(1.0) as usize;
 let mut state=seed;
 let mut return_samples=Vec::with_capacity(iterations);
 let mut sharpe_samples=Vec::with_capacity(iterations);
 let mut win_samples=Vec::with_capacity(iterations);
 if returns.len()>=3{
  for _ in 0..iterations{
   let sample=circular_block_sample(&returns,return_block,&mut state);
   let average=mean(&sample);
   let variance=sample.iter().map(|v|(v-average).powi(2)).sum::<f64>()/(sample.len()-1) as f64;
   return_samples.push(average*100.0);
   if variance>f64::EPSILON{sharpe_samples.push(average/variance.sqrt())}
  }
 }
 if !trades.is_empty(){
  for _ in 0..iterations{
   let sample=circular_block_sample(&trades,trade_block,&mut state);
   win_samples.push(sample.iter().filter(|v|**v>0.0).count() as f64/sample.len() as f64*100.0);
  }
 }
 ExecutionBootstrapIntervals{
  return_ci_95_pct:percentile_interval(return_samples),
  sharpe_ci_95:percentile_interval(sharpe_samples),
  win_rate_ci_95_pct:percentile_interval(win_samples),
  iterations,block_length:return_block,seed,
 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn execution_bootstrap_intervals_are_seeded_and_repeatable() {
        let returns=[0.01,-0.02,0.015,0.004,-0.003,0.008,0.012];
        let trades=[1.0,-0.5,0.25,-0.1,0.7];
        let a=bootstrap_execution_metrics(&returns,&trades,1_000,77);
        let b=bootstrap_execution_metrics(&returns,&trades,1_000,77);
        assert_eq!(a.return_ci_95_pct,b.return_ci_95_pct);
        assert_eq!(a.sharpe_ci_95,b.sharpe_ci_95);
        assert_eq!(a.win_rate_ci_95_pct,b.win_rate_ci_95_pct);
    }

    #[test]
    fn bootstrap_is_deterministic_and_bounded_by_observed_range() {
        let values = [0.2, -0.1, 0.4, 0.3, -0.2, 0.1, 0.25, -0.05];
        let a = infer_fold_returns(&values, 1, 1_000, 42);
        let b = infer_fold_returns(&values, 1, 1_000, 42);
        assert_eq!(a.bootstrap_mean_ci_95_pct, b.bootstrap_mean_ci_95_pct);
        let [lo, hi] = a.bootstrap_mean_ci_95_pct.unwrap();
        assert!(lo <= hi);
        assert!(lo >= -0.200_000_000_1 && hi <= 0.400_000_000_1);
        assert_eq!(a.bootstrap_iterations, 1_000);
    }

    #[test]
    fn multiple_testing_adjustment_never_increases_significance() {
        let values = [0.01, -0.02, 0.015, -0.005, 0.008, -0.01, 0.02, -0.005];
        let single = infer_fold_returns(&values, 1, 1_000, 7);
        let many = infer_fold_returns(&values, 20, 1_000, 7);
        assert!(many.bonferroni_adjusted_psr.unwrap()
            < single.bonferroni_adjusted_psr.unwrap());
    }

    #[test]
    fn insufficient_observations_do_not_fabricate_inference() {
        let result = infer_fold_returns(&[0.1, 0.2], 3, 1_000, 1);
        assert!((result.mean_fold_return_pct.unwrap() - 0.15).abs() < 1e-12);
        assert!(result.observed_sharpe.is_none());
        assert!(result.bootstrap_mean_ci_95_pct.is_none());
    }

    #[test]
    fn constant_fold_returns_have_no_fabricated_sharpe_probability() {
        let result = infer_fold_returns(&[0.0, 0.0, 0.0, 0.0], 10, 1_000, 9);
        assert_eq!(result.bootstrap_mean_ci_95_pct, Some([0.0, 0.0]));
        assert!(result.observed_sharpe.is_none());
        assert!(result.probabilistic_sharpe.is_none());
        assert!(result.bonferroni_adjusted_psr.is_none());
    }

    #[test]
    fn non_finite_observations_are_excluded() {
        let result = infer_fold_returns(&[0.1, f64::NAN, 0.3, f64::INFINITY, 0.2], 1, 1_000, 1);
        assert_eq!(result.observations, 3);
        assert!(result.mean_fold_return_pct.unwrap().is_finite());
    }
}
