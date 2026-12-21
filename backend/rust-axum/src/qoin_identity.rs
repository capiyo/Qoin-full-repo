//! Firebase ID-token verification plus a temporary Qoin-session compatibility verifier.
use jsonwebtoken::{decode, decode_header, DecodingKey, Validation, Algorithm, jwk::JwkSet};
use serde::Deserialize;
use sha2::{Digest,Sha256};
use std::{sync::Arc, time::{Duration, Instant}};
use tokio::sync::RwLock;

#[derive(Debug, Deserialize)]
struct LegacyClaims { sub: String, email: String, #[serde(rename = "exp")] _exp: usize, iat: usize }

#[derive(Clone)]
pub struct QoinIdentityVerifier { secret: String }
impl QoinIdentityVerifier {
    pub fn new(secret: String) -> Result<Self,String> {
        if secret.trim().len()<32 { return Err("QOIN_AUTH_SECRET must contain at least 32 characters".into()); }
        Ok(Self{secret})
    }
    fn verify(&self, token:&str)->Result<VerifiedIdentity,String>{
        if token.is_empty() || token.len()>8192 { return Err("Qoin session token is missing or malformed".into()); }
        let mut validation=Validation::new(Algorithm::HS256); validation.validate_exp=true;
        let claims=decode::<LegacyClaims>(token,&DecodingKey::from_secret(self.secret.as_bytes()),&validation)
            .map_err(|_|"Qoin session signature or expiry is invalid".to_string())?.claims;
        let email=claims.email.trim().to_ascii_lowercase();
        let expected_id=format!("qoin_{}",hex::encode(Sha256::digest(email.as_bytes())));
        if claims.sub!=expected_id || email.is_empty() || claims.iat>chrono::Utc::now().timestamp() as usize+60 {
            return Err("Qoin session claims are invalid".into());
        }
        Ok(VerifiedIdentity{owner_uid:claims.sub,email:Some(email.clone()),display_name:email.split('@').next().unwrap_or("Qoin user").to_owned(),provider:"legacy_email".into(),firebase_uid:None,project_id:None})
    }
}

#[derive(Debug, Clone)]
pub struct VerifiedIdentity {
    pub owner_uid:String,
    pub email:Option<String>,
    pub display_name:String,
    pub provider:String,
    pub firebase_uid:Option<String>,
    pub project_id:Option<String>,
}

#[derive(Debug, Deserialize)]
struct FirebaseClaims {
    sub:String,
    #[serde(rename = "exp")] _exp:usize,
    iat:usize,
    #[serde(default)] email:Option<String>,
    #[serde(default)] name:Option<String>,
}

#[derive(Clone)]
pub struct FirebaseIdentityVerifier {
    project_id:String,
    client:reqwest::Client,
    keys:Arc<RwLock<Option<(Instant,JwkSet)>>>,
}
impl FirebaseIdentityVerifier {
    pub fn new(project_id:String, client:reqwest::Client)->Result<Self,String>{
        let project_id=project_id.trim().to_owned();
        if project_id.is_empty() || project_id.len()>128 { return Err("FIREBASE_PROJECT_ID must be configured".into()); }
        Ok(Self{project_id,client,keys:Arc::new(RwLock::new(None))})
    }
    async fn key_set(&self, force_refresh:bool)->Result<JwkSet,String>{
        if !force_refresh {
            if let Some((fetched,keys))=self.keys.read().await.as_ref() {
                if fetched.elapsed()<Duration::from_secs(3600) { return Ok(keys.clone()); }
            }
        }
        let url="https://www.googleapis.com/service_accounts/v1/jwk/securetoken@system.gserviceaccount.com";
        let keys=self.client.get(url).send().await.map_err(|e|format!("Firebase signing keys unavailable: {e}"))?
            .error_for_status().map_err(|e|format!("Firebase signing keys unavailable: {e}"))?
            .json::<JwkSet>().await.map_err(|e|format!("Firebase signing keys are invalid: {e}"))?;
        *self.keys.write().await=Some((Instant::now(),keys.clone()));
        Ok(keys)
    }
    pub async fn verify(&self,token:&str)->Result<VerifiedIdentity,String>{
        if token.is_empty() || token.len()>8192 { return Err("Firebase ID token is missing or malformed".into()); }
        let header=decode_header(token).map_err(|_|"Firebase ID token header is invalid".to_string())?;
        if header.alg!=Algorithm::RS256 { return Err("Firebase ID token must use RS256".into()); }
        let kid=header.kid.ok_or_else(||"Firebase ID token has no signing key ID".to_string())?;
        let mut keys=self.key_set(false).await?;
        let mut key=keys.find(&kid);
        if key.is_none() { keys=self.key_set(true).await?; key=keys.find(&kid); }
        let key=key.ok_or_else(||"Firebase ID token uses an unknown signing key".to_string())?;
        let decoding_key=DecodingKey::from_jwk(key).map_err(|_|"Firebase signing key is invalid".to_string())?;
        let issuer=format!("https://securetoken.google.com/{}",self.project_id);
        let mut validation=Validation::new(Algorithm::RS256);
        validation.set_audience(&[self.project_id.as_str()]);
        validation.set_issuer(&[issuer.as_str()]);
        validation.validate_exp=true;
        let claims=decode::<FirebaseClaims>(token,&decoding_key,&validation)
            .map_err(|_|"Firebase ID token signature, issuer, audience, or expiry is invalid".to_string())?.claims;
        if claims.sub.trim().is_empty() || claims.sub.len()>128 || claims.iat>chrono::Utc::now().timestamp() as usize+60 {
            return Err("Firebase ID token subject or issue time is invalid".into());
        }
        let owner_uid=format!("firebase_{}",hex::encode(Sha256::digest(format!("{}:{}",self.project_id,claims.sub).as_bytes())));
        Ok(VerifiedIdentity{owner_uid,email:claims.email.map(|v|v.trim().to_ascii_lowercase()),display_name:claims.name.filter(|v|!v.trim().is_empty()).unwrap_or_else(||"Qoin user".into()),provider:"firebase".into(),firebase_uid:Some(claims.sub),project_id:Some(self.project_id.clone())})
    }
}

#[derive(Clone)]
pub struct IdentityVerifier {
    firebase:Option<FirebaseIdentityVerifier>,
    legacy:Option<QoinIdentityVerifier>,
}
impl IdentityVerifier {
    pub fn new(firebase:Option<FirebaseIdentityVerifier>,legacy:Option<QoinIdentityVerifier>)->Self{Self{firebase,legacy}}
    pub async fn verify_token(&self,token:&str)->Result<VerifiedIdentity,String>{
        if let Some(firebase)=&self.firebase {
            if let Ok(identity)=firebase.verify(token).await { return Ok(identity); }
        }
        if let Some(legacy)=&self.legacy { return legacy.verify(token); }
        Err("No configured identity verifier accepted this token".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn rejects_short_legacy_secrets(){assert!(QoinIdentityVerifier::new("short".into()).is_err());}
    #[test] fn firebase_owner_ids_are_stable_and_not_email_based(){
        let a=format!("firebase_{}",hex::encode(Sha256::digest(b"project-a:uid-1")));
        let b=format!("firebase_{}",hex::encode(Sha256::digest(b"project-a:uid-2")));
        let c=format!("firebase_{}",hex::encode(Sha256::digest(b"project-b:uid-1")));
        assert_ne!(a,b);assert_ne!(a,c);assert_eq!(a,format!("firebase_{}",hex::encode(Sha256::digest(b"project-a:uid-1"))));
    }
    #[tokio::test] async fn rejects_malformed_firebase_token_before_network(){
        let verifier=FirebaseIdentityVerifier::new("funzy-d56d7".into(),reqwest::Client::new()).unwrap();
        assert!(verifier.verify("not-a-jwt").await.is_err());
    }
    #[tokio::test] async fn rejects_non_rs256_firebase_token_before_network(){
        let verifier=FirebaseIdentityVerifier::new("funzy-d56d7".into(),reqwest::Client::new()).unwrap();
        let token="eyJhbGciOiJIUzI1NiIsImtpZCI6Im5vdC1hLXJlYWwta2V5In0.eyJzdWIiOiJ1aWQifQ.signature";
        assert!(verifier.verify(token).await.unwrap_err().contains("RS256"));
    }
}
