//! Per-user broker credential envelope handling.
//! Browser-side hybrid encryption uses RSA-OAEP(SHA-256) to wrap a random AES-256-GCM key.
//! Only the server private key can open the envelope. MongoDB stores the original envelope,
//! never plaintext credentials. The private key is supplied only through the deployment secret store.
use aes_gcm::{aead::{Aead, AeadCore, KeyInit}, Aes256Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rsa::{pkcs8::{DecodePrivateKey, EncodePublicKey, LineEnding}, Oaep, RsaPrivateKey};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroize;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SealedCredentialEnvelope {
    pub(crate) version: u8,
    pub(crate) wrapped_key: String,
    pub(crate) nonce: String,
    pub(crate) ciphertext: String,
}

/// Provider-neutral decrypted credential payload. Provider handlers validate the fields
/// they require. Defaults preserve compatibility with the existing Exness payload while
/// allowing API-key, token/passphrase and private-key providers to share one vault format.
#[derive(Serialize)]
pub(crate) struct UserBrokerCredentials {
    pub(crate) api_key: String,
    pub(crate) api_secret: String,
    pub(crate) api_token: String,
    pub(crate) username: String,
    pub(crate) password: String,
    pub(crate) passphrase: String,
    pub(crate) account_id: String,
    pub(crate) environment: String,
    pub(crate) private_signing_key: String,
    pub(crate) trader_gateway: String,
    pub(crate) payments_api_host: String,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct UserBrokerCredentialsWire {
    api_key: String,
    api_secret: String,
    api_token: String,
    username: String,
    password: String,
    passphrase: String,
    account_id: String,
    environment: String,
    private_signing_key: String,
    trader_gateway: String,
    payments_api_host: String,
}

impl<'de> Deserialize<'de> for UserBrokerCredentials {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = UserBrokerCredentialsWire::deserialize(deserializer)?;
        Ok(Self {
            api_key: wire.api_key,
            api_secret: wire.api_secret,
            api_token: wire.api_token,
            username: wire.username,
            password: wire.password,
            passphrase: wire.passphrase,
            account_id: wire.account_id,
            environment: wire.environment,
            private_signing_key: wire.private_signing_key,
            trader_gateway: wire.trader_gateway,
            payments_api_host: wire.payments_api_host,
        })
    }
}

impl Drop for UserBrokerCredentials {
    fn drop(&mut self) {
        self.api_key.zeroize();
        self.api_secret.zeroize();
        self.api_token.zeroize();
        self.username.zeroize();
        self.password.zeroize();
        self.passphrase.zeroize();
        self.account_id.zeroize();
        self.environment.zeroize();
        self.private_signing_key.zeroize();
        self.trader_gateway.zeroize();
        self.payments_api_host.zeroize();
    }
}

/// Compatibility alias for existing Exness call sites.
pub(crate) type ExnessUserCredentials = UserBrokerCredentials;

fn private_key() -> Result<RsaPrivateKey, String> {
    let mut pem = std::env::var("QOIN_CREDENTIAL_SEAL_PRIVATE_KEY_PEM")
        .map_err(|_| "per-user broker credential encryption is not configured".to_string())?;
    if pem.len() > 16_384 {
        pem.zeroize();
        return Err("credential encryption key is invalid".into());
    }
    let parsed = RsaPrivateKey::from_pkcs8_pem(&pem)
        .map_err(|_| "credential encryption key is invalid".to_string());
    pem.zeroize();
    parsed
}

pub(crate) fn public_key_pem() -> Result<String, String> {
    let private = private_key()?;
    private.to_public_key().to_public_key_pem(LineEnding::LF)
        .map_err(|_| "credential encryption public key could not be prepared".into())
}

/// Native clients without a WebCrypto implementation submit credentials only over
/// HTTPS. The server immediately seals the payload with the same RSA-OAEP/AES-GCM
/// envelope used by browser clients; only the envelope is persisted.
pub(crate) fn encrypt_provider_credentials(
    payload: &UserBrokerCredentials,
) -> Result<SealedCredentialEnvelope, String> {
    let private = private_key()?;
    encrypt_provider_credentials_with_key(&private, payload)
}

fn encrypt_provider_credentials_with_key(
    private: &RsaPrivateKey,
    payload: &UserBrokerCredentials,
) -> Result<SealedCredentialEnvelope, String> {
    let mut plaintext = serde_json::to_vec(payload)
        .map_err(|_| "broker credential payload could not be encoded".to_owned())?;
    let mut rng = OsRng;
    let mut aes_key = Aes256Gcm::generate_key(&mut rng);
    let nonce = Aes256Gcm::generate_nonce(&mut rng);
    let cipher = Aes256Gcm::new(&aes_key);
    let encrypted = cipher.encrypt(&nonce, plaintext.as_ref());
    plaintext.zeroize();
    let ciphertext = match encrypted {
        Ok(value) => value,
        Err(_) => {
            aes_key.as_mut_slice().zeroize();
            return Err("broker credentials could not be encrypted".into());
        }
    };
    let wrapped_result = private.to_public_key().encrypt(
        &mut rng,
        Oaep::new::<Sha256>(),
        aes_key.as_slice(),
    );
    aes_key.as_mut_slice().zeroize();
    let mut wrapped_key = wrapped_result
        .map_err(|_| "broker credential encryption key could not be wrapped".to_owned())?;
    let envelope = SealedCredentialEnvelope {
        version: 1,
        wrapped_key: STANDARD.encode(&wrapped_key),
        nonce: STANDARD.encode(nonce.as_slice()),
        ciphertext: STANDARD.encode(&ciphertext),
    };
    wrapped_key.zeroize();
    Ok(envelope)
}

pub(crate) fn decrypt_provider_credentials(
    envelope: &SealedCredentialEnvelope,
) -> Result<UserBrokerCredentials, String> {
    let private = private_key()?;
    decrypt_provider_credentials_with_key(envelope, &private)
}

fn decrypt_provider_credentials_with_key(
    envelope: &SealedCredentialEnvelope,
    private: &RsaPrivateKey,
) -> Result<UserBrokerCredentials, String> {
    if envelope.version != 1 || envelope.wrapped_key.len() > 2048
        || envelope.nonce.len() > 64 || envelope.ciphertext.len() > 32_768 {
        return Err("encrypted credential envelope is invalid or too large".into());
    }
    let mut wrapped_key = STANDARD.decode(&envelope.wrapped_key)
        .map_err(|_| "encrypted credential envelope is invalid".to_string())?;
    let nonce_bytes = STANDARD.decode(&envelope.nonce)
        .map_err(|_| "encrypted credential envelope is invalid".to_string())?;
    let ciphertext = STANDARD.decode(&envelope.ciphertext)
        .map_err(|_| "encrypted credential envelope is invalid".to_string())?;
    if nonce_bytes.len() != 12 || ciphertext.is_empty() || ciphertext.len() > 24_000 {
        wrapped_key.zeroize();
        return Err("encrypted credential envelope is invalid".into());
    }
    let decrypted_key = private.decrypt(Oaep::new::<Sha256>(), &wrapped_key);
    wrapped_key.zeroize();
    let mut aes_key = decrypted_key
        .map_err(|_| "broker credentials could not be decrypted".to_string())?;
    if aes_key.len() != 32 {
        aes_key.zeroize();
        return Err("broker credentials could not be decrypted".into());
    }
    let cipher = Aes256Gcm::new_from_slice(&aes_key)
        .map_err(|_| "broker credentials could not be decrypted".to_string())?;
    aes_key.zeroize();
    let mut plaintext = cipher.decrypt(Nonce::from_slice(&nonce_bytes), ciphertext.as_ref())
        .map_err(|_| "broker credentials could not be decrypted".to_string())?;
    let decoded = serde_json::from_slice::<UserBrokerCredentials>(&plaintext)
        .map_err(|_| "broker credential payload is invalid".to_string());
    plaintext.zeroize();
    decoded
}


/// Backward-compatible name retained for existing Exness-specific callers.
pub(crate) fn decrypt_exness_credentials(
    envelope: &SealedCredentialEnvelope,
) -> Result<ExnessUserCredentials, String> {
    decrypt_provider_credentials(envelope)
}


/// Resolve credentials only for the authenticated owner and the exact linked provider
/// account. This is the common vault read path used by execution adapters; it never
/// falls back to deployment-wide credentials.
pub(crate) async fn load_user_credentials(
    database: &mongodb::Database,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
) -> Result<UserBrokerCredentials, String> {
    if owner_uid.trim().is_empty()
        || account_id.trim().is_empty()
        || broker_id.is_empty()
        || broker_id.len() > 48
        || !broker_id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err("broker account identity is invalid".into());
    }

    let accounts = database.collection::<mongodb::bson::Document>("broker_accounts");
    let _mapping = accounts.find_one(
        mongodb::bson::doc! {
            "owner_uid": owner_uid,
            "broker_id": broker_id,
            "account_id": account_id,
            "status": { "$in": ["active", "pending_verification"] },
        },
        None,
    ).await.map_err(|_| "broker account ownership lookup is unavailable".to_string())?
        .ok_or_else(|| "broker account is not linked to this user".to_string())?;

    let owners = accounts.count_documents(
        mongodb::bson::doc! {
            "broker_id": broker_id,
            "account_id": account_id,
            "status": { "$in": ["active", "pending_verification"] },
        },
        None,
    ).await.map_err(|_| "broker account ownership check is unavailable".to_string())?;
    if owners != 1 {
        return Err("broker account ownership is ambiguous".into());
    }

    let connections = database.collection::<mongodb::bson::Document>("broker_connections");
    let connection = connections.find_one(
        mongodb::bson::doc! {
            "owner_uid": owner_uid,
            "broker_id": broker_id,
            "account_id": account_id,
            "status": "active",
        },
        None,
    ).await.map_err(|_| "broker credential lookup is unavailable".to_string())?
        .ok_or_else(|| "validated broker credentials are not connected".to_string())?;

    let envelope_document = connection.get_document("sealed_envelope")
        .map_err(|_| "stored broker credential envelope is invalid".to_string())?
        .clone();
    let envelope = mongodb::bson::from_document::<SealedCredentialEnvelope>(envelope_document)
        .map_err(|_| "stored broker credential envelope is invalid".to_string())?;
    validate_envelope_shape(&envelope)?;
    decrypt_provider_credentials(&envelope)
}

pub(crate) fn validate_provider_payload(
    provider_id: &str,
    payload: &UserBrokerCredentials,
) -> Result<(), String> {
    let descriptor = crate::providers::credential_descriptors().into_iter()
        .find(|item| item.provider_id == provider_id)
        .ok_or_else(|| "provider does not publish a supported credential descriptor".to_string())?;
    for field in descriptor.fields.iter().filter(|field| field.required) {
        let value = match field.key {
            "api_key" => &payload.api_key,
            "api_secret" => &payload.api_secret,
            "api_token" => &payload.api_token,
            "username" => &payload.username,
            "password" => &payload.password,
            "passphrase" => &payload.passphrase,
            "account_id" => &payload.account_id,
            "private_signing_key" => &payload.private_signing_key,
            "trader_gateway" => &payload.trader_gateway,
            "payments_api_host" => &payload.payments_api_host,
            _ => return Err("provider credential descriptor contains an unsupported field".into()),
        };
        if value.trim().is_empty() {
            return Err(format!("required credential field {} is missing", field.key));
        }
    }
    if !descriptor.environments.is_empty()
        && !descriptor.environments.iter().any(|environment|
            environment.eq_ignore_ascii_case(payload.environment.trim()))
    {
        return Err("selected broker environment is not supported by this provider".into());
    }
    if payload.account_id.len() > 128
        || !payload.account_id.bytes().all(|byte|
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err("broker account reference is invalid".into());
    }
    if provider_id.starts_with("binance_")
        && (payload.api_key.len() > 256 || payload.api_secret.len() > 512
            || !payload.api_key.is_ascii() || !payload.api_secret.is_ascii())
    {
        return Err("Binance API credentials exceed the supported format".into());
    }
    Ok(())
}

pub(crate) fn validate_provider_account_snapshot(
    provider_id: &str,
    expected_account_id: &str,
    snapshot: &serde_json::Value,
) -> Result<(), String> {
    let data = snapshot.get("payload").or_else(||snapshot.get("data")).unwrap_or(snapshot);
    match provider_id {
        "binance_usdm" => {
            if data.get("canTrade").and_then(serde_json::Value::as_bool).is_some() {
                // A valid read-only futures key may return canTrade=false. The
                // connection is valid for market data, not live order dispatch.
                Ok(())
            } else {
                Err("Binance USD-M API key did not return an account permission snapshot".into())
            }
        }
        "alpaca" => {
            let actual=data.get("id").and_then(serde_json::Value::as_str).unwrap_or_default();
            if actual!=expected_account_id { return Err("Alpaca account identity does not match the submitted account ID".into()); }
            if data.get("status").and_then(serde_json::Value::as_str)!=Some("ACTIVE")
                || data.get("account_blocked").and_then(serde_json::Value::as_bool)!=Some(false)
            {
                return Err("Alpaca account is not active or is blocked".into());
            }
            // Credential linking proves account identity/read access. A
            // trading_blocked account can still be useful for market data.
            Ok(())
        }
        "oanda" => {
            if snapshot.get("accounts").and_then(serde_json::Value::as_array).is_some_and(|accounts| accounts.iter().any(|account| account.get("id").and_then(serde_json::Value::as_str)==Some(expected_account_id))) { Ok(()) } else { Err("OANDA account identity was not returned for this token".into()) }
        }
        "ig" => {
            if snapshot.get("accounts").and_then(serde_json::Value::as_array).is_some_and(|accounts| accounts.iter().any(|account| account.get("accountId").and_then(serde_json::Value::as_str)==Some(expected_account_id))) { Ok(()) } else { Err("IG account identity was not returned for this login".into()) }
        }
        "exness" => {
            let settings=data.get("settings").unwrap_or(data);
            let actual=["account_id","accountId","id"].iter().find_map(|key|
                data.get(*key).or_else(||settings.get(*key)).and_then(serde_json::Value::as_str)
            ).unwrap_or_default();
            if actual!=expected_account_id { return Err("Exness account identity does not match the submitted account ID".into()); }
            let status=["account_status","status"].iter().find_map(|key|settings.get(*key).or_else(||data.get(*key)).and_then(serde_json::Value::as_str))
                .unwrap_or_default().to_ascii_lowercase();
            if !matches!(status.as_str(),"active"|"enabled"|"open") {
                return Err("Exness account is not active".into());
            }
            // Credential linking proves owner/account identity and read access.
            // Trading permission is verified separately by the broker adapter.
            Ok(())
        }
        _ => Err("provider account snapshot validation is not implemented".into()),
    }
}

pub(crate) fn validate_envelope_shape(envelope: &SealedCredentialEnvelope) -> Result<(), String> {
    if envelope.version != 1 || envelope.wrapped_key.is_empty()
        || envelope.nonce.is_empty() || envelope.ciphertext.is_empty()
        || envelope.wrapped_key.len() > 2048 || envelope.nonce.len() > 64
        || envelope.ciphertext.len() > 32_768 {
        return Err("encrypted credential envelope is invalid or too large".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_credential_sealing_round_trips_through_the_browser_envelope_format() {
        let mut rng = OsRng;
        let private = RsaPrivateKey::new(&mut rng, 2048).expect("test RSA key");
        let credentials = serde_json::from_str::<UserBrokerCredentials>(
            r#"{"api_key":"native-key","api_secret":"native-secret","account_id":"account-1","environment":"testnet"}"#
        ).expect("valid native credential payload");
        let envelope = encrypt_provider_credentials_with_key(&private, &credentials)
            .expect("seal native credentials");
        assert!(validate_envelope_shape(&envelope).is_ok());
        let opened = decrypt_provider_credentials_with_key(&envelope, &private)
            .expect("open native credential envelope");
        assert_eq!(opened.api_key, "native-key");
        assert_eq!(opened.api_secret, "native-secret");
        assert_eq!(opened.account_id, "account-1");
        assert_eq!(opened.environment, "testnet");
    }

    #[test]
    fn rejects_unsupported_or_oversized_envelopes() {
        let bad = SealedCredentialEnvelope {
            version: 2, wrapped_key: "a".into(), nonce: "b".into(), ciphertext: "c".into(),
        };
        assert!(validate_envelope_shape(&bad).is_err());
        let large = SealedCredentialEnvelope {
            version: 1, wrapped_key: "a".into(), nonce: "b".into(),
            ciphertext: "x".repeat(32_769),
        };
        assert!(validate_envelope_shape(&large).is_err());
    }
    #[test]
    fn provider_neutral_payload_accepts_binance_credentials() {
        let credentials = serde_json::from_str::<UserBrokerCredentials>(
            r#"{"api_key":"key","api_secret":"secret","account_id":"spot-123","environment":"testnet"}"#
        ).unwrap();
        assert_eq!(credentials.api_key, "key");
        assert_eq!(credentials.api_secret, "secret");
        assert_eq!(credentials.account_id, "spot-123");
        assert_eq!(credentials.environment, "testnet");
        assert!(credentials.private_signing_key.is_empty());
    }

    #[test]
    fn provider_neutral_payload_keeps_exness_fields_compatible() {
        let credentials = serde_json::from_str::<UserBrokerCredentials>(
            r#"{"api_key":"key","private_signing_key":"signing","account_id":"123","trader_gateway":"https://gateway.example","payments_api_host":"https://payments.example"}"#
        ).unwrap();
        assert_eq!(credentials.private_signing_key, "signing");
        assert_eq!(credentials.trader_gateway, "https://gateway.example");
        assert!(credentials.api_secret.is_empty());
    }

    #[test]
    fn provider_account_snapshot_validation_rejects_bad_permissions_and_identity() {
        let valid_alpaca=serde_json::json!({
            "id":"alpaca-1","status":"ACTIVE","trading_blocked":false,"account_blocked":false
        });
        assert!(validate_provider_account_snapshot("alpaca","alpaca-1",&valid_alpaca).is_ok());
        assert!(validate_provider_account_snapshot("alpaca","other",&valid_alpaca).is_err());
        let read_only_alpaca=serde_json::json!({
            "id":"alpaca-1","status":"ACTIVE","trading_blocked":true,"account_blocked":false
        });
        assert!(validate_provider_account_snapshot("alpaca","alpaca-1",&read_only_alpaca).is_ok());
        let blocked_alpaca=serde_json::json!({
            "id":"alpaca-1","status":"ACTIVE","trading_blocked":false,"account_blocked":true
        });
        assert!(validate_provider_account_snapshot("alpaca","alpaca-1",&blocked_alpaca).is_err());
        let read_only_usdm=serde_json::json!({"canTrade":false,"assets":[]});
        let trading_usdm=serde_json::json!({"canTrade":true,"assets":[]});
        let invalid_usdm=serde_json::json!({"assets":[]});
        assert!(validate_provider_account_snapshot("binance_usdm","account-1",&read_only_usdm).is_ok());
        assert!(validate_provider_account_snapshot("binance_usdm","account-1",&trading_usdm).is_ok());
        assert!(validate_provider_account_snapshot("binance_usdm","account-1",&invalid_usdm).is_err());
        let exness_read_only=serde_json::json!({
            "account_id":"12345",
            "settings":{"account_status":"active","trade_mode":"view-only"}
        });
        assert!(validate_provider_account_snapshot("exness","12345",&exness_read_only).is_ok());
        // A read-only USD-M key is valid for market-data purposes. It must
        // remain ineligible for live trading through the separate permission gate.
        assert!(validate_provider_account_snapshot(
            "binance_usdm","acct",&serde_json::json!({"canTrade":false})
        ).is_ok());
        assert!(validate_provider_account_snapshot(
            "exness","10001",&serde_json::json!({"account_id":"10001","status":"active","trade_mode":"demo"})
        ).is_ok());
        assert!(validate_provider_account_snapshot(
            "exness","10001",&serde_json::json!({"account_id":"10001","status":"active","trade_mode":"readonly"})
        ).is_err());
    }

    #[test]
    fn descriptor_validation_fails_closed_for_missing_secrets_and_invalid_environment() {
        let missing_secret = serde_json::from_str::<UserBrokerCredentials>(
            r#"{"api_key":"key","account_id":"acct","environment":"testnet"}"#
        ).unwrap();
        assert!(validate_provider_payload("binance_usdm", &missing_secret).is_err());
        let invalid_environment = serde_json::from_str::<UserBrokerCredentials>(
            r#"{"api_key":"key","api_secret":"secret","account_id":"acct","environment":"production"}"#
        ).unwrap();
        assert!(validate_provider_payload("binance_usdm", &invalid_environment).is_err());
        assert!(validate_provider_payload("unknown_provider", &invalid_environment).is_err());
    }

    #[test]
    fn oanda_personal_token_requires_supported_environment_and_secret() {
        let practice = serde_json::from_str::<UserBrokerCredentials>(
            r#"{"api_token":"oanda-secret-token","environment":"practice"}"#
        ).unwrap();
        assert!(validate_provider_payload("oanda", &practice).is_ok());
        let missing = serde_json::from_str::<UserBrokerCredentials>(
            r#"{"environment":"live"}"#
        ).unwrap();
        assert!(validate_provider_payload("oanda", &missing).is_err());
        let invalid = serde_json::from_str::<UserBrokerCredentials>(
            r#"{"api_token":"token","environment":"production"}"#
        ).unwrap();
        assert!(validate_provider_payload("oanda", &invalid).is_err());
    }

    #[test]
    fn provider_neutral_payload_rejects_unknown_fields() {
        assert!(serde_json::from_str::<UserBrokerCredentials>(
            r#"{"api_key":"key","unrecognized":"secret"}"#
        ).is_err());
    }

}
