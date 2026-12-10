//! Explicit opt-in gates for legacy MongoDB writers outside the state-paced
//! persistence allowlist. Missing or unrecognized values are always disabled.
fn value_is_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

pub(crate) fn explicitly_enabled(name: &str) -> bool {
    let value = std::env::var(name).ok();
    value_is_enabled(value.as_deref())
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_empty_and_unrecognized_values_are_disabled() {
        assert!(!super::value_is_enabled(None));
        assert!(!super::value_is_enabled(Some("")));
        assert!(!super::value_is_enabled(Some("false")));
        assert!(!super::value_is_enabled(Some("enabled")));
    }

    #[test]
    fn only_explicit_truthy_values_enable_legacy_writes() {
        for value in ["1", "true", "TRUE", "yes", "on"] {
            assert!(super::value_is_enabled(Some(value)));
        }
    }
}
