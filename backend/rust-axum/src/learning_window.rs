//! Shared causal learning-window selection policy for Scanner and historical replay.
//!
//! Only prior completed observations and their quality may influence a selected
//! duration. Bounds are deployment-configurable and validated on every call.

pub(crate) fn configured_bounds() -> (i64, i64) {
    let minimum = std::env::var("QOIN_LEARNING_WINDOW_MIN_MINUTES")
        .ok().and_then(|value| value.parse::<i64>().ok()).unwrap_or(5).clamp(1, 240);
    let maximum = std::env::var("QOIN_LEARNING_WINDOW_MAX_MINUTES")
        .ok().and_then(|value| value.parse::<i64>().ok()).unwrap_or(15).clamp(minimum, 720);
    (minimum, maximum)
}

pub(crate) fn select_minutes(observations: u64, data_quality: f64, minimum: i64, maximum: i64) -> i64 {
    let minimum = minimum.clamp(1, 240);
    let maximum = maximum.clamp(minimum, 720);
    if !data_quality.is_finite() { return maximum; }
    let quality = data_quality.clamp(0.0, 1.0);
    let count = observations as f64;
    let coverage = count / (count + 120.0);
    let evidence_strength = (quality * coverage).clamp(0.0, 1.0);
    let span = (maximum - minimum) as f64;
    ((maximum as f64 - span * evidence_strength).round() as i64)
        .clamp(minimum, maximum)
}

pub(crate) fn select_configured(observations: u64, data_quality: f64) -> i64 {
    let (minimum, maximum) = configured_bounds();
    select_minutes(observations, data_quality, minimum, maximum)
}

#[cfg(test)]
mod tests {
    use super::select_minutes;

    #[test]
    fn selection_uses_only_supplied_prior_evidence_and_respects_bounds() {
        let sparse = select_minutes(0, 0.0, 5, 45);
        let medium = select_minutes(60, 0.90, 5, 45);
        let strong = select_minutes(1_000, 0.99, 5, 45);
        assert_eq!(sparse, 45);
        assert!(medium < sparse && medium > strong);
        assert!(strong >= 5 && strong <= 45);
        assert_eq!(select_minutes(1_000, 1.0, 12, 27), 12);
        assert_eq!(select_minutes(1_000, f64::NAN, 5, 45), 45);
        assert_eq!(select_minutes(0, 1.0, 12, 27), 27);
    }

    #[test]
    fn invalid_bounds_are_safely_normalized() {
        assert_eq!(select_minutes(0, 0.0, 0, -1), 1);
        assert_eq!(select_minutes(1_000, 1.0, 30, 10), 30);
    }
}
