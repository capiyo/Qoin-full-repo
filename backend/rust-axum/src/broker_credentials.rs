//! Per-user broker credential envelope handling.
//! Browser-side hybrid encryption uses RSA-OAEP(SHA-256) to wrap a random AES-256-GCM key.
//! Only the server private key can open the envelope. MongoDB stores the original envelope,
//! never plaintext credentials. The private key is supplied only through the deployment secret store.
use aes_gcm::{aead::{Aead, KeyInit}, Aes256Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rsa::{pkcs8::{DecodePrivateKey, EncodePublicKey, LineEnding}, Oaep, RsaPrivateKey};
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExnessUserCredentials {
    pub(crate) api_key: String,
    pub(crate) private_signing_key: String,
    pub(crate) account_id: String,
    pub(crate) trader_gateway: String,
    pub(crate) payments_api_host: String,
}
impl Drop for ExnessUserCredentials {
    fn drop(&mut self) {
        self.api_key.zeroize();
        self.private_signing_key.zeroize();
        self.account_id.zeroize();
        self.trader_gateway.zeroize();
        self.payments_api_host.zeroize();
    }
}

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

pub(crate) fn decrypt_exness_credentials(
    envelope: &SealedCredentialEnvelope,
) -> Result<ExnessUserCredentials, String> {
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
        return Err("encrypted credential envelope is invalid".into());
    }
    let private = private_key()?;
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
    let decoded = serde_json::from_slice::<ExnessUserCredentials>(&plaintext)
        .map_err(|_| "broker credential payload is invalid".to_string());
    plaintext.zeroize();
    decoded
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
}
