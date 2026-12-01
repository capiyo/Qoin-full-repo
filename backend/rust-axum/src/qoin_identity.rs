//! Qoin-owned signed-session verification. No Firebase service is contacted.
use jsonwebtoken::{decode, DecodingKey, Validation, Algorithm};
use serde::Deserialize;
use sha2::{Digest,Sha256};
use sha2::{Digest,Sha256};

#[derive(Debug, Deserialize)]
struct Claims { sub: String, email: String, exp: usize, iat: usize }

#[derive(Clone)]
pub struct QoinIdentityVerifier { secret: String }
impl QoinIdentityVerifier {
    pub fn new(secret: String) -> Result<Self,String> {
        if secret.trim().len()<32 { return Err("QOIN_AUTH_SECRET must contain at least 32 characters".into()); }
        Ok(Self{secret})
    }
    pub async fn verify_session(&self, token:&str)->Result<String,String>{
        if token.is_empty() || token.len()>8192 { return Err("Qoin session token is missing or malformed".into()); }
        let mut validation=Validation::new(Algorithm::HS256); validation.validate_exp=true;
        let claims=decode::<Claims>(token,&DecodingKey::from_secret(self.secret.as_bytes()),&validation)
            .map_err(|_|"Qoin session signature or expiry is invalid".to_string())?.claims;
        let expected_id=format!("qoin_{}",hex::encode(Sha256::digest(claims.email.trim().to_ascii_lowercase().as_bytes())));
        if claims.sub!=expected_id || claims.email.is_empty() || claims.iat>chrono::Utc::now().timestamp() as usize+60 {
            return Err("Qoin session claims are invalid".into());
        }
        Ok(claims.sub)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn rejects_short_secrets(){assert!(QoinIdentityVerifier::new("short".into()).is_err());}
}
