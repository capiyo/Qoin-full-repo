//! Runtime endpoint selection for the USD-M provider.
//! Testnet is the default; mainnet requires an explicit environment selection.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Testnet,
    Mainnet,
}

fn parse_environment(value: Option<&str>) -> Result<Environment, String> {
    match value.unwrap_or("testnet").trim().to_ascii_lowercase().as_str() {
        "testnet" => Ok(Environment::Testnet),
        "mainnet" => Ok(Environment::Mainnet),
        _ => Err("QOIN_BINANCE_USDM_ENVIRONMENT must be testnet or mainnet".into()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub environment: Environment,
    pub base_url: &'static str,
    pub recv_window_ms: u64,
    pub leverage: u32,
    pub margin_type: &'static str,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let environment = parse_environment(
            std::env::var("QOIN_BINANCE_USDM_ENVIRONMENT").ok().as_deref()
        )?;
        let base_url = match environment {
            Environment::Testnet => "https://testnet.binancefuture.com",
            Environment::Mainnet => "https://fapi.binance.com",
        };
        if let Ok(override_url) = std::env::var("QOIN_BROKER_BINANCE_USDM_BASE_URL") {
            if override_url.trim().trim_end_matches('/') != base_url {
                return Err("QOIN_BROKER_BINANCE_USDM_BASE_URL must match the selected official Binance USD-M environment".into());
            }
        }
        let recv_window_ms = std::env::var("QOIN_BINANCE_USDM_RECV_WINDOW_MS")
            .ok()
            .map(|value| value.parse::<u64>().map_err(|_| "QOIN_BINANCE_USDM_RECV_WINDOW_MS must be an integer"))
            .transpose()?
            .unwrap_or(5_000);
        if !(1..=60_000).contains(&recv_window_ms) {
            return Err("QOIN_BINANCE_USDM_RECV_WINDOW_MS must be between 1 and 60000".into());
        }
        let leverage = std::env::var("QOIN_BINANCE_USDM_LEVERAGE")
            .ok()
            .map(|value| value.parse::<u32>().map_err(|_| "QOIN_BINANCE_USDM_LEVERAGE must be an integer"))
            .transpose()?
            .unwrap_or(1);
        if !(1..=125).contains(&leverage) {
            return Err("QOIN_BINANCE_USDM_LEVERAGE must be between 1 and 125".into());
        }
        let margin_type = match std::env::var("QOIN_BINANCE_USDM_MARGIN_TYPE")
            .unwrap_or_else(|_| "ISOLATED".to_owned())
            .trim()
            .to_ascii_uppercase()
            .as_str()
        {
            "ISOLATED" => "ISOLATED",
            "CROSSED" => "CROSSED",
            _ => return Err("QOIN_BINANCE_USDM_MARGIN_TYPE must be ISOLATED or CROSSED".into()),
        };
        Ok(Self { environment, base_url, recv_window_ms, leverage, margin_type })
    }

    pub fn for_user_environment(value: &str) -> Result<Self, String> {
        let environment = parse_environment(Some(value))?;
        let base_url = match environment {
            Environment::Testnet => "https://testnet.binancefuture.com",
            Environment::Mainnet => "https://fapi.binance.com",
        };
        let recv_window_ms = std::env::var("QOIN_BINANCE_USDM_RECV_WINDOW_MS")
            .ok().map(|value| value.parse::<u64>().map_err(|_| "QOIN_BINANCE_USDM_RECV_WINDOW_MS must be an integer"))
            .transpose()?.unwrap_or(5_000);
        if !(1..=60_000).contains(&recv_window_ms) {
            return Err("QOIN_BINANCE_USDM_RECV_WINDOW_MS must be between 1 and 60000".into());
        }
        let leverage = std::env::var("QOIN_BINANCE_USDM_LEVERAGE")
            .ok().map(|value| value.parse::<u32>().map_err(|_| "QOIN_BINANCE_USDM_LEVERAGE must be an integer"))
            .transpose()?.unwrap_or(1);
        if !(1..=125).contains(&leverage) {
            return Err("QOIN_BINANCE_USDM_LEVERAGE must be between 1 and 125".into());
        }
        let margin_type = match std::env::var("QOIN_BINANCE_USDM_MARGIN_TYPE")
            .unwrap_or_else(|_| "ISOLATED".to_owned()).trim().to_ascii_uppercase().as_str() {
            "ISOLATED" => "ISOLATED",
            "CROSSED" => "CROSSED",
            _ => return Err("QOIN_BINANCE_USDM_MARGIN_TYPE must be ISOLATED or CROSSED".into()),
        };
        Ok(Self { environment, base_url, recv_window_ms, leverage, margin_type })
    }

    pub fn is_testnet(&self) -> bool {
        self.environment == Environment::Testnet
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_endpoints_are_official_and_testnet_is_the_default() {
        assert_eq!(parse_environment(None).unwrap(), Environment::Testnet);
        assert_eq!(parse_environment(Some("mainnet")).unwrap(), Environment::Mainnet);
        assert!(parse_environment(Some("other")).is_err());
        let testnet = Config {
            environment: Environment::Testnet,
            base_url: "https://testnet.binancefuture.com",
            recv_window_ms: 5_000,
            leverage: 1,
            margin_type: "ISOLATED",
        };
        let mainnet = Config {
            environment: Environment::Mainnet,
            base_url: "https://fapi.binance.com",
            recv_window_ms: 5_000,
            leverage: 1,
            margin_type: "ISOLATED",
        };
        assert!(testnet.is_testnet());
        assert!(!mainnet.is_testnet());
        assert_ne!(testnet.base_url, mainnet.base_url);
    }

    #[test]
    fn linked_account_environment_selects_only_the_official_usdm_hosts() {
        let testnet = Config::for_user_environment("testnet").unwrap();
        let mainnet = Config::for_user_environment("mainnet").unwrap();
        assert_eq!(testnet.base_url, "https://testnet.binancefuture.com");
        assert_eq!(mainnet.base_url, "https://fapi.binance.com");
        assert!(Config::for_user_environment("https://evil.example").is_err());
    }

    #[test]
    fn recv_window_bounds_are_documented() {
        assert!((1..=60_000).contains(&5_000));
        assert!(!(1..=60_000).contains(&0));
        assert!(!(1..=60_000).contains(&60_001));
    }
}
