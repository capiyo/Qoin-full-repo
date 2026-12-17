use axum::{extract::State, http::StatusCode, Json};
use hmac::{Hmac, Mac};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation, Algorithm};
use mongodb::{bson::{doc, DateTime, Document}, Collection};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest,Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use crate::AppState;

type HmacSha256 = Hmac<Sha256>;

#[derive(Deserialize)]
pub(crate) struct RequestCode { pub email: String }
#[derive(Deserialize)]
pub(crate) struct VerifyCode { pub email: String, pub code: String }
#[derive(Serialize)]
pub(crate) struct AuthResponse { pub token: String, pub user: AuthUser }
#[derive(Serialize)]
pub(crate) struct AuthUser { pub id: String, pub email: String, pub display_name: String }
#[derive(Serialize, Deserialize)]
struct Claims { sub: String, email: String, exp: usize, iat: usize }

fn normalize_email(value: &str) -> Result<String, StatusCode> {
    let email=value.trim().to_ascii_lowercase();
    if email.len()>254 || !email.contains('@') || email.split('@').count()!=2 || email.chars().any(char::is_whitespace) { return Err(StatusCode::BAD_REQUEST); }
    Ok(email)
}
fn digest(secret: &str, value: &str) -> String {
    let mut mac=HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(value.as_bytes()); hex::encode(mac.finalize().into_bytes())
}
fn user_id(email: &str) -> String { format!("qoin_{}", hex::encode(Sha256::digest(email.as_bytes()))) }
fn now() -> usize { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as usize }

pub(crate) async fn request_code(State(s): State<AppState>, Json(input): Json<RequestCode>) -> Result<Json<serde_json::Value>, StatusCode> {
    let email=normalize_email(&input.email)?;
    if s.auth_email_api_key.is_empty() || s.auth_secret.len()<32 || s.auth_email_from.is_empty() { return Err(StatusCode::SERVICE_UNAVAILABLE); }
    let codes:Collection<Document>=s.database.collection("email_verification_codes");
    let existing=codes.find_one(doc!{"email":&email},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    if existing.as_ref().and_then(|d|d.get_datetime("sent_at").ok()).is_some_and(|t| DateTime::now().timestamp_millis()-t.timestamp_millis()<60_000) { return Err(StatusCode::TOO_MANY_REQUESTS); }
    let code=format!("{:06}",rand::thread_rng().gen_range(0..1_000_000u32));
    let expires=DateTime::from_millis(DateTime::now().timestamp_millis()+600_000);
    let payload=serde_json::json!({"from":&s.auth_email_from,"to":[&email],"subject":"Your Funspot verification code","text":format!("Your Funspot verification code is {code}. It expires in 10 minutes. If you did not request this, ignore this email.")});
    let response=s.http_client.post("https://api.resend.com/emails").bearer_auth(&s.auth_email_api_key).json(&payload).send().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
    if !response.status().is_success() { tracing::error!(status=%response.status(),"Qoin verification email delivery failed"); return Err(StatusCode::BAD_GATEWAY); }
    codes.update_one(doc!{"email":&email},doc!{"$set":{"code_hash":digest(&s.auth_secret,&format!("{email}:{code}")),"expires_at":expires,"sent_at":DateTime::now(),"attempts":0}},Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(Json(serde_json::json!({"ok":true,"message":"If the address is eligible, a verification code has been sent."})))
}

pub(crate) async fn verify_code(State(s): State<AppState>, Json(input): Json<VerifyCode>) -> Result<Json<AuthResponse>, StatusCode> {
    let email=normalize_email(&input.email)?;
    if input.code.len()!=6 || !input.code.bytes().all(|b|b.is_ascii_digit()) || s.auth_secret.len()<32 { return Err(StatusCode::BAD_REQUEST); }
    let codes:Collection<Document>=s.database.collection("email_verification_codes");
    let record=codes.find_one(doc!{"email":&email},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::UNAUTHORIZED)?;
    if record.get_i32("attempts").unwrap_or(0)>=5 || record.get_datetime("expires_at").map_err(|_|StatusCode::UNAUTHORIZED)?.timestamp_millis()<DateTime::now().timestamp_millis() { return Err(StatusCode::UNAUTHORIZED); }
    let expected=record.get_str("code_hash").map_err(|_|StatusCode::UNAUTHORIZED)?;
    let supplied=digest(&s.auth_secret,&format!("{email}:{}",input.code));
    if !constant_time_eq(expected.as_bytes(),supplied.as_bytes()) {
        codes.update_one(doc!{"email":&email},doc!{"$inc":{"attempts":1}},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
        return Err(StatusCode::UNAUTHORIZED);
    }
    codes.delete_one(doc!{"email":&email},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    let id=user_id(&email);
    let users:Collection<Document>=s.database.collection("qoin_users");
    users.update_one(doc!{"_id":&id},doc!{"$setOnInsert":{"email":&email,"status":"active","created_at":DateTime::now()},"$set":{"email_verified_at":DateTime::now(),"last_login_at":DateTime::now()}},Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    let issued=now();
    let claims=Claims{sub:id.clone(),email:email.clone(),iat:issued,exp:issued+60*60*24*30};
    let token=encode(&Header::new(Algorithm::HS256),&claims,&EncodingKey::from_secret(s.auth_secret.as_bytes())).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(AuthResponse{token,user:AuthUser{id,email:email.clone(),display_name:email.split('@').next().unwrap_or("Qoin user").to_owned()}}))
}
fn constant_time_eq(a:&[u8],b:&[u8])->bool { if a.len()!=b.len(){return false;} a.iter().zip(b).fold(0u8,|acc,(x,y)|acc|(x^y))==0 }
pub(crate) fn verify_session(secret:&str, token:&str)->Result<(String,String),StatusCode>{
    if secret.len()<32 || token.len()>8192{return Err(StatusCode::UNAUTHORIZED);}
    let mut validation=Validation::new(Algorithm::HS256); validation.validate_exp=true;
    let claims=decode::<Claims>(token,&DecodingKey::from_secret(secret.as_bytes()),&validation).map_err(|_|StatusCode::UNAUTHORIZED)?.claims;
    if claims.sub!=user_id(&claims.email) {return Err(StatusCode::UNAUTHORIZED);}
    Ok((claims.sub,claims.email))
}

pub(crate) async fn me(State(s):State<AppState>, headers:axum::http::HeaderMap)->Result<Json<serde_json::Value>,StatusCode>{
    let authorization=headers.get(axum::http::header::AUTHORIZATION).and_then(|v|v.to_str().ok()).ok_or(StatusCode::UNAUTHORIZED)?;
    let token=authorization.strip_prefix("Bearer ").ok_or(StatusCode::UNAUTHORIZED)?;
    let verifier=s.identity_verifier.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let identity=verifier.verify_token(token).await.map_err(|error|{
        tracing::warn!(reason=%error,"Funspot identity endpoint rejected an ID token");
        StatusCode::UNAUTHORIZED
    })?;
    let users:Collection<Document>=s.database.collection("qoin_users");
    let mut set_on_insert=doc!{"status":"active","created_at":DateTime::now(),"auth_provider":&identity.provider};
    if let Some(project_id)=identity.project_id.as_deref(){set_on_insert.insert("firebase_project_id",project_id);}
    if let Some(firebase_uid)=identity.firebase_uid.as_deref(){set_on_insert.insert("firebase_uid",firebase_uid);}
    let mut set=doc!{"last_login_at":DateTime::now(),"display_name":&identity.display_name};
    if let Some(email)=identity.email.as_deref(){set.insert("email",email);}
    users.update_one(doc!{"_id":&identity.owner_uid},doc!{"$setOnInsert":set_on_insert,"$set":set},Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    let user=users.find_one(doc!{"_id":&identity.owner_uid,"status":"active"},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::UNAUTHORIZED)?;
    let email=user.get_str("email").ok().map(str::to_owned).or(identity.email).unwrap_or_default();
    let display_name=user.get_str("display_name").ok().map(str::to_owned).unwrap_or(identity.display_name);
    Ok(Json(serde_json::json!({"user":{"id":identity.owner_uid,"email":email,"display_name":display_name}})))
}
