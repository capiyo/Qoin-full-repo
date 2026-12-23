//! Broker-neutral OAuth 2.0 authorization-code + PKCE integration.
//! Provider configuration is deployment-owned JSON in QOIN_BROKER_OAUTH_PROVIDERS.
//! OAuth tokens are encrypted at rest with QOIN_BROKER_OAUTH_TOKEN_KEY (base64 32-byte key).
use axum::{extract::{Query,State},http::{HeaderMap,StatusCode},response::Redirect,Json};
use base64::{engine::general_purpose::{STANDARD,URL_SAFE_NO_PAD},Engine as _};
use mongodb::bson::{doc,DateTime,Document};
use rand::{rngs::OsRng,RngCore};
use serde::{Deserialize,Serialize};
use sha2::{Digest,Sha256};
use std::collections::HashMap;
use crate::{AppState,qoin_auth};

#[derive(Clone,Deserialize)]
#[serde(deny_unknown_fields)]
struct Provider {
  authorization_url:String, token_url:String, client_id:String, client_secret:String,
  redirect_uri:String, #[serde(default)] scopes:Vec<String>,
  #[serde(default="default_client_auth")] client_auth:String,
  #[serde(default="default_token_method")] token_method:String,
  #[serde(default="default_true")] pkce:bool,
  #[serde(default)] authorization_params:HashMap<String,String>,
  #[serde(default="default_access_token_field")] access_token_field:String,
  #[serde(default="default_refresh_token_field")] refresh_token_field:String,
  #[serde(default="default_expires_in_field")] expires_in_field:String,
  #[serde(default)] revocation_url:Option<String>,
  #[serde(default)] accounts_url:Option<String>,
  #[serde(default)] accounts_path:Option<String>,
  #[serde(default)] account_id_path:Option<String>,
  #[serde(default)] account_name_path:Option<String>,
  #[serde(default)] account_type_path:Option<String>,
  #[serde(default)] account_currency_path:Option<String>,
  #[serde(default="default_ctrader_environment")] ctrader_environment:String,
}
type Registry=HashMap<String,Provider>;
#[derive(Deserialize)] pub(crate) struct StartQuery { pub broker_id:String }
#[derive(Deserialize)] pub(crate) struct CallbackQuery { pub code:Option<String>, pub state:Option<String>, pub error:Option<String>, #[serde(rename="error_description")] _error_description:Option<String> }
#[derive(Serialize)] pub(crate) struct StartResponse { authorization_url:String, state_expires_at_ms:i64, broker_id:String }
fn now_ms()->i64{DateTime::now().timestamp_millis()}
fn default_token_method()->String{"post".into()}
fn default_client_auth()->String{"basic".into()}
fn default_true()->bool{true}
fn default_access_token_field()->String{"access_token".into()}
fn default_refresh_token_field()->String{"refresh_token".into()}
fn default_expires_in_field()->String{"expires_in".into()}
fn default_ctrader_environment()->String{"live".into()}
fn json_scalar_string(value:&serde_json::Value)->Option<String>{value.as_str().map(str::to_owned).or_else(||value.as_i64().map(|v|v.to_string())).or_else(||value.as_u64().map(|v|v.to_string()))}
fn registry()->Result<Registry,StatusCode>{
 let raw=std::env::var("QOIN_BROKER_OAUTH_PROVIDERS").unwrap_or_else(|_| "{}".to_owned());
 if raw.len()>64*1024{return Err(StatusCode::SERVICE_UNAVAILABLE);}
 let mut parsed:Registry=serde_json::from_str(&raw).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 // cTrader is one OAuth application serving Pepperstone and IC Markets accounts.
 // Its app credentials belong to Qoin's backend deployment, never to end users.
 if let (Ok(client_id),Ok(client_secret),Ok(redirect_uri))=(
   std::env::var("QOIN_CTRADER_CLIENT_ID"),
   std::env::var("QOIN_CTRADER_CLIENT_SECRET"),
   std::env::var("QOIN_CTRADER_REDIRECT_URI"),
 ) {
   let environment=std::env::var("QOIN_CTRADER_ENVIRONMENT").unwrap_or_else(|_|"live".to_owned());
   parsed.entry("ctrader".to_owned()).or_insert(Provider{
     authorization_url:"https://id.ctrader.com/my/settings/openapi/grantingaccess/".to_owned(),
     token_url:"https://openapi.ctrader.com/apps/token".to_owned(),
     client_id,client_secret,redirect_uri,scopes:vec!["trading".to_owned()],
     client_auth:"query".to_owned(),token_method:"get".to_owned(),pkce:false,
     authorization_params:HashMap::from([("product".to_owned(),"web".to_owned())]),
     access_token_field:"accessToken".to_owned(),refresh_token_field:"refreshToken".to_owned(),
     expires_in_field:"expiresIn".to_owned(),revocation_url:None,accounts_url:None,
     accounts_path:None,account_id_path:None,account_name_path:None,account_type_path:None,
     account_currency_path:None,ctrader_environment:environment,
   });
 }
 Ok(parsed.into_iter().filter(|(id,p)|valid_id(id)&&valid_https(&p.authorization_url)&&valid_https(&p.token_url)&&valid_https(&p.redirect_uri)&&p.revocation_url.as_ref().is_none_or(|v|valid_https(v))&&p.accounts_url.as_ref().is_none_or(|v|valid_https(v))&&matches!(p.client_auth.as_str(),"basic"|"post"|"query")&&matches!(p.token_method.as_str(),"get"|"post")&&matches!(p.ctrader_environment.as_str(),"live"|"demo")&&!p.access_token_field.is_empty()&&!p.refresh_token_field.is_empty()&&!p.expires_in_field.is_empty()&&p.authorization_params.len()<=32&&p.authorization_params.iter().all(|(k,v)|!k.is_empty()&&k.len()<=64&&v.len()<=512&&!k.bytes().chain(v.bytes()).any(|b|b.is_ascii_control()))&&!p.client_id.is_empty()&&p.client_id.len()<=512&&!p.client_secret.is_empty()&&p.client_secret.len()<=4096&&p.scopes.len()<=64&&p.scopes.iter().all(|scope|!scope.is_empty()&&scope.len()<=128&&!scope.bytes().any(|b|b.is_ascii_control()))).collect())
}
fn valid_id(s:&str)->bool{!s.is_empty()&&s.len()<=64&&s.bytes().all(|b|b.is_ascii_lowercase()||b.is_ascii_digit()||b==b'_'||b==b'-')}
fn valid_https(s:&str)->bool{url::Url::parse(s).is_ok_and(|u|u.scheme()=="https"&&u.host_str().is_some())}
fn random_token(n:usize)->String{let mut b=vec![0u8;n];OsRng.fill_bytes(&mut b);URL_SAFE_NO_PAD.encode(b)}
fn hash(s:&str)->String{hex::encode(Sha256::digest(s.as_bytes()))}
async fn owner(s:&AppState,h:&HeaderMap)->Result<(String,String),StatusCode>{
 let raw=h.get(axum::http::header::AUTHORIZATION).and_then(|v|v.to_str().ok()).and_then(|v|v.strip_prefix("Bearer ")).ok_or(StatusCode::UNAUTHORIZED)?;
 if let Ok(v)=qoin_auth::verify_session(&s.auth_secret,raw){return Ok(v);}
 let verifier=s.identity_verifier.as_ref().ok_or(StatusCode::UNAUTHORIZED)?;
 let id=verifier.verify_token(raw).await.map_err(|_|StatusCode::UNAUTHORIZED)?;
 Ok((id.owner_uid,id.email.unwrap_or_default()))
}
pub(crate) async fn providers()->Result<Json<serde_json::Value>,StatusCode>{
 let items:Vec<String>=registry().map(|providers|providers.keys().cloned().collect()).unwrap_or_default();Ok(Json(serde_json::json!({"items":items})))
}
pub(crate) fn has_provider(broker_id:&str)->bool{registry().is_ok_and(|providers|providers.contains_key(broker_id))}

pub(crate) async fn start(State(s):State<AppState>,headers:HeaderMap,Query(q):Query<StartQuery>)->Result<Json<StartResponse>,StatusCode>{
 let (owner_uid,_)=owner(&s,&headers).await?;
 if !valid_id(&q.broker_id){return Err(StatusCode::BAD_REQUEST);}
 let providers=registry()?;let p=providers.get(&q.broker_id).ok_or(StatusCode::NOT_FOUND)?;
 let state=random_token(32);let verifier=random_token(48);let challenge=URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
 let expires=now_ms()+10*60*1000;
 let states=s.database.collection::<Document>("broker_oauth_states");
 states.create_index(mongodb::IndexModel::builder().keys(doc!{"expires_at":1}).options(mongodb::options::IndexOptions::builder().expire_after(std::time::Duration::from_secs(0)).build()).build(),None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 states.insert_one(doc!{"state_hash":hash(&state),"owner_uid":owner_uid,"broker_id":&q.broker_id,"code_verifier":verifier,"expires_at_ms":expires,"expires_at":DateTime::from_millis(expires),"created_at":DateTime::now()},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let mut url=url::Url::parse(&p.authorization_url).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 {let mut pairs=url.query_pairs_mut();pairs.append_pair("response_type","code").append_pair("client_id",&p.client_id).append_pair("redirect_uri",&p.redirect_uri).append_pair("state",&state);if p.pkce{pairs.append_pair("code_challenge",&challenge).append_pair("code_challenge_method","S256");}
 if !p.scopes.is_empty(){pairs.append_pair("scope",&p.scopes.join(" "));}for (key,value) in &p.authorization_params{pairs.append_pair(key,value);}}
 Ok(Json(StartResponse{authorization_url:url.to_string(),state_expires_at_ms:expires,broker_id:q.broker_id}))
}
pub(crate) async fn callback(State(s):State<AppState>,Query(q):Query<CallbackQuery>)->Result<Redirect,StatusCode>{
 if q.error.is_some(){
   let state=q.state.filter(|v|v.len()>=32&&v.len()<=256).ok_or(StatusCode::BAD_REQUEST)?;
   let states=s.database.collection::<Document>("broker_oauth_states");
   let pending=states.find_one_and_delete(doc!{"state_hash":hash(&state)},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::UNAUTHORIZED)?;
   if pending.get_i64("expires_at_ms").unwrap_or(0)<now_ms(){return Err(StatusCode::UNAUTHORIZED);}
   let broker=pending.get_str("broker_id").map_err(|_|StatusCode::UNAUTHORIZED)?.to_owned();
   let return_raw=std::env::var("QOIN_BROKER_OAUTH_RETURN_URL").map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
   let mut return_url=url::Url::parse(&return_raw).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
   if return_url.scheme()!="https"||return_url.host_str().is_none(){return Err(StatusCode::SERVICE_UNAVAILABLE);}
   return_url.query_pairs_mut().append_pair("broker_oauth","error").append_pair("broker_id",&broker);
   return Ok(Redirect::to(return_url.as_str()));
 }
 let code=q.code.filter(|v|!v.is_empty()&&v.len()<=4096).ok_or(StatusCode::BAD_REQUEST)?;
 let state=q.state.filter(|v|v.len()>=32&&v.len()<=256).ok_or(StatusCode::BAD_REQUEST)?;
 let states=s.database.collection::<Document>("broker_oauth_states");
 let pending=states.find_one_and_delete(doc!{"state_hash":hash(&state)},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::UNAUTHORIZED)?;
 if pending.get_i64("expires_at_ms").unwrap_or(0)<now_ms(){return Err(StatusCode::UNAUTHORIZED);}
 let broker=pending.get_str("broker_id").map_err(|_|StatusCode::UNAUTHORIZED)?.to_owned();
 let owner_uid=pending.get_str("owner_uid").map_err(|_|StatusCode::UNAUTHORIZED)?.to_owned();
 let verifier=pending.get_str("code_verifier").map_err(|_|StatusCode::UNAUTHORIZED)?.to_owned();
 let providers=registry()?;let p=providers.get(&broker).ok_or(StatusCode::NOT_FOUND)?;
 let mut form=vec![("grant_type","authorization_code".to_owned()),("code",code.clone()),("redirect_uri",p.redirect_uri.clone()),("client_id",p.client_id.clone())];
 if p.pkce{form.push(("code_verifier",verifier));}
 if matches!(p.client_auth.as_str(),"post"|"query"){form.push(("client_secret",p.client_secret.clone()));}
 let mut request=if p.token_method=="get"{s.http_client.get(&p.token_url).query(&form)}else{s.http_client.post(&p.token_url).form(&form)};
 if p.client_auth=="basic"{request=request.basic_auth(&p.client_id,Some(&p.client_secret));}
 let response=request.send().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 if !response.status().is_success(){tracing::warn!(broker_id=%broker,status=%response.status(),"broker OAuth token exchange rejected");return Err(StatusCode::BAD_GATEWAY);}
 let token:serde_json::Value=response.json().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let access=token.get(&p.access_token_field).and_then(|v|v.as_str()).filter(|v|!v.is_empty()).ok_or(StatusCode::BAD_GATEWAY)?.to_owned();
 let refresh=token.get(&p.refresh_token_field).and_then(|v|v.as_str()).map(str::to_owned);
 let token_type=token.get("token_type").and_then(|v|v.as_str()).unwrap_or("Bearer").to_owned();
 let refresh_available=refresh.is_some();
 let expires_in=json_i64(token.get(&p.expires_in_field),3600).clamp(60,31_536_000);
 let key_raw=std::env::var("QOIN_BROKER_OAUTH_TOKEN_KEY").map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let key=URL_SAFE_NO_PAD.decode(&key_raw).or_else(|_|STANDARD.decode(&key_raw)).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 if key.len()!=32{return Err(StatusCode::SERVICE_UNAVAILABLE);}
 use aes_gcm::{aead::{Aead,KeyInit},Aes256Gcm,Nonce};
 let cipher=Aes256Gcm::new_from_slice(&key).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let mut nonce_bytes=[0u8;12];OsRng.fill_bytes(&mut nonce_bytes);
 let plaintext=serde_json::to_vec(&serde_json::json!({"access_token":access,"refresh_token":refresh,"token_type":token_type})).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
 let ciphertext=cipher.encrypt(Nonce::from_slice(&nonce_bytes),plaintext.as_ref()).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;

 let connections=s.database.collection::<Document>("broker_oauth_connections");
 connections.update_one(doc!{"owner_uid":&owner_uid,"broker_id":&broker},doc!{"$set":{"owner_uid":&owner_uid,"broker_id":&broker,"encrypted_tokens":URL_SAFE_NO_PAD.encode(ciphertext),"nonce":URL_SAFE_NO_PAD.encode(nonce_bytes),"token_encryption":"AES-256-GCM","expires_at_ms":now_ms()+expires_in*1000,"status":"authorized","updated_at":DateTime::now()},"$setOnInsert":{"created_at":DateTime::now()}},Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let return_raw=std::env::var("QOIN_BROKER_OAUTH_RETURN_URL").map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let mut return_url=url::Url::parse(&return_raw).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 if return_url.scheme()!="https"||return_url.host_str().is_none(){return Err(StatusCode::SERVICE_UNAVAILABLE);}
 return_url.query_pairs_mut().append_pair("broker_oauth","connected").append_pair("broker_id",&broker).append_pair("refresh_token_available",if refresh_available{"true"}else{"false"});
 Ok(Redirect::to(return_url.as_str()))
}
pub(crate) async fn list(State(s):State<AppState>,headers:HeaderMap)->Result<Json<serde_json::Value>,StatusCode>{
 let (owner_uid,_)=owner(&s,&headers).await?;let c=s.database.collection::<Document>("broker_oauth_connections");
 let mut cursor=c.find(doc!{"owner_uid":owner_uid,"status":"authorized"},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 use futures_util::TryStreamExt;let mut items=Vec::new();while let Some(d)=cursor.try_next().await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?{items.push(serde_json::json!({"broker_id":d.get_str("broker_id").unwrap_or_default(),"status":"authorized","expires_at_ms":d.get_i64("expires_at_ms").unwrap_or_default()}));}
 Ok(Json(serde_json::json!({"items":items})))
}
async fn revoke_ig_session(s:&AppState,owner_uid:&str)->&'static str{
 let token=match access_token(s,owner_uid,"ig").await{Ok(v)=>v,Err(_)=>return "revocation_failed"};
 let c=s.database.collection::<Document>("broker_oauth_connections");
 let record=match c.find_one(doc!{"owner_uid":owner_uid,"broker_id":"ig"},None).await{Ok(Some(v))=>v,_=>return "revocation_failed"};
 let nonce=match record.get_str("nonce").ok().and_then(|v|URL_SAFE_NO_PAD.decode(v).ok()){Some(v)=>v,None=>return "revocation_failed"};
 let ciphertext=match record.get_str("encrypted_tokens").ok().and_then(|v|URL_SAFE_NO_PAD.decode(v).ok()){Some(v)=>v,None=>return "revocation_failed"};
 let key_raw=match std::env::var("QOIN_BROKER_OAUTH_TOKEN_KEY"){Ok(v)=>v,Err(_)=>return "revocation_failed"};
 let key=match URL_SAFE_NO_PAD.decode(&key_raw).or_else(|_|STANDARD.decode(&key_raw)){Ok(v)=>v,Err(_)=>return "revocation_failed"};
 if key.len()!=32||nonce.len()!=12{return "revocation_failed";}
 use aes_gcm::{aead::{Aead,KeyInit},Aes256Gcm,Nonce};
 let cipher=match Aes256Gcm::new_from_slice(&key){Ok(v)=>v,Err(_)=>return "revocation_failed"};
 let plaintext=match cipher.decrypt(Nonce::from_slice(&nonce),ciphertext.as_ref()){Ok(v)=>v,Err(_)=>return "revocation_failed"};
 let tokens:serde_json::Value=match serde_json::from_slice(&plaintext){Ok(v)=>v,Err(_)=>return "revocation_failed"};
 let api_key=match tokens.get("api_key").and_then(serde_json::Value::as_str){Some(v)=>v,None=>return "revocation_failed"};
 let base=match tokens.get("base_url").and_then(serde_json::Value::as_str){Some(v) if matches!(v,"https://api.ig.com/gateway/deal"|"https://demo-api.ig.com/gateway/deal")=>v,_=>return "revocation_failed"};
 match s.http_client.delete(format!("{}/session",base)).header("X-IG-API-KEY",api_key).header("Authorization",format!("Bearer {}",token)).header("Version","1").send().await{Ok(response) if response.status().is_success()=>"revoked",_=>"revocation_failed"}
}

pub(crate) async fn revoke(State(s):State<AppState>,headers:HeaderMap,Query(q):Query<StartQuery>)->Result<Json<serde_json::Value>,StatusCode>{
 let (owner_uid,_)=owner(&s,&headers).await?;if !valid_id(&q.broker_id){return Err(StatusCode::BAD_REQUEST);}
 let provider_revocation=if q.broker_id=="ig" {
   revoke_ig_session(&s,&owner_uid).await
 } else {
   let providers=registry().unwrap_or_default();let provider=providers.get(&q.broker_id);
   if let Some(p)=provider.filter(|p|p.revocation_url.is_some()){
     match access_token(&s,&owner_uid,&q.broker_id).await {
       Ok(token)=>{
         let endpoint=p.revocation_url.as_ref().expect("checked above");
         let mut form=vec![("token",token.as_str()),("client_id",p.client_id.as_str())];
         if matches!(p.client_auth.as_str(),"post"|"query"){form.push(("client_secret",p.client_secret.as_str()));}
         let mut request=if p.token_method=="get"{s.http_client.get(endpoint).query(&form)}else{s.http_client.post(endpoint).form(&form)};
         if p.client_auth=="basic"{request=request.basic_auth(&p.client_id,Some(&p.client_secret));}
         match request.send().await{Ok(response) if response.status().is_success()=>"revoked",_=>"revocation_failed"}
       },
       Err(_)=>"revocation_failed"
     }
   }else{"not_supported"}
 };
 let c=s.database.collection::<Document>("broker_oauth_connections");
 c.update_one(doc!{"owner_uid":&owner_uid,"broker_id":&q.broker_id},doc!{"$set":{"status":"revoked","encrypted_tokens":mongodb::bson::Bson::Null,"nonce":mongodb::bson::Bson::Null,"provider_revocation":provider_revocation,"revoked_at":DateTime::now()}},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 Ok(Json(serde_json::json!({"revoked":true,"broker_id":q.broker_id,"provider_revocation":provider_revocation})))
}

/// cTrader account discovery uses the official JSON WebSocket protocol, not REST.
fn ctrader_scope_allows(scope: Option<&serde_json::Value>, require_trade: bool) -> bool {
 let numeric = scope.and_then(serde_json::Value::as_i64);
 let named = scope.and_then(serde_json::Value::as_str);
 if require_trade {
  numeric == Some(1) || named == Some("SCOPE_TRADE")
 } else {
  matches!(numeric, Some(0 | 1)) || matches!(named, Some("SCOPE_VIEW" | "SCOPE_TRADE"))
 }
}

pub(crate) async fn ctrader_account_authorized(
 database:&mongodb::Database,owner_uid:&str,account_id:&str,access_token:&str,
)->Result<(),StatusCode>{
 ctrader_authorized_with_scope(database,owner_uid,account_id,access_token,true).await
}

pub(crate) async fn ctrader_market_data_account_authorized(
 database:&mongodb::Database,owner_uid:&str,account_id:&str,access_token:&str,
)->Result<(),StatusCode>{
 ctrader_authorized_with_scope(database,owner_uid,account_id,access_token,false).await
}

async fn ctrader_authorized_with_scope(
 database:&mongodb::Database,owner_uid:&str,account_id:&str,access_token:&str,
 require_trade:bool,
)->Result<(),StatusCode>{
 let linked=database.collection::<Document>("broker_accounts").find_one(doc!{"owner_uid":owner_uid,"broker_id":"ctrader","account_id":account_id,"oauth_authorized":true},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 if linked.is_none(){return Err(StatusCode::UNAUTHORIZED);}
 let providers=registry()?;let p=providers.get("ctrader").ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
 use futures_util::SinkExt;
 use tokio_tungstenite::{connect_async,tungstenite::Message};
 let host=if p.ctrader_environment=="demo" {"demo.ctraderapi.com"} else {"live.ctraderapi.com"};
 let (mut socket,_)=tokio::time::timeout(std::time::Duration::from_secs(10),connect_async(format!("wss://{}:5036",host))).await.map_err(|_|StatusCode::GATEWAY_TIMEOUT)?.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let auth=serde_json::json!({"clientMsgId":"qoin-adapter-auth","payloadType":2100,"payload":{"clientId":p.client_id,"clientSecret":p.client_secret}});
 socket.send(Message::Text(auth.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let _=ctrader_receive_payload(&mut socket,2101).await?;
 let request=serde_json::json!({"clientMsgId":"qoin-adapter-accounts","payloadType":2149,"payload":{"accessToken":access_token}});
 socket.send(Message::Text(request.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let result=ctrader_receive_payload(&mut socket,2150).await?;
 if !ctrader_scope_allows(result.get("permissionScope"),require_trade){return Err(StatusCode::UNAUTHORIZED);}
 let accounts=result.get("ctidTraderAccount").and_then(serde_json::Value::as_array).ok_or(StatusCode::BAD_GATEWAY)?;
 let expected_live=p.ctrader_environment=="live";
 let found=accounts.iter().any(|account|account.get("ctidTraderAccountId").and_then(serde_json::Value::as_u64).map(|v|v.to_string()).or_else(||account.get("ctidTraderAccountId").and_then(serde_json::Value::as_i64).map(|v|v.to_string())).or_else(||account.get("ctidTraderAccountId").and_then(serde_json::Value::as_str).map(str::to_owned)).as_deref()==Some(account_id)&&account.get("isLive").and_then(serde_json::Value::as_bool)==Some(expected_live));
 if !found{return Err(StatusCode::UNAUTHORIZED);}
 let account_numeric=account_id.parse::<u64>().map_err(|_|StatusCode::BAD_REQUEST)?;
 let account_auth=serde_json::json!({"clientMsgId":"qoin-account-auth","payloadType":2102,"payload":{"ctidTraderAccountId":account_numeric,"accessToken":access_token}});
 socket.send(Message::Text(account_auth.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let account_result=ctrader_receive_payload(&mut socket,2103).await?;
 let authorized_id=account_result.get("ctidTraderAccountId").and_then(serde_json::Value::as_u64);
 if authorized_id==Some(account_numeric){Ok(())}else{Err(StatusCode::UNAUTHORIZED)}
}

async fn discover_ig_accounts(s:&AppState,owner_uid:&str)->Result<Json<serde_json::Value>,StatusCode>{
 let token=access_token(s,owner_uid,"ig").await?;
 let (api_key,base)=ig_session_api_context(&s.database,owner_uid).await?;
 let response=s.http_client.get(format!("{}/accounts",base)).header("X-IG-API-KEY",api_key).header("Authorization",format!("Bearer {}",token)).header("Version","1").header("Accept","application/json; charset=UTF-8").send().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 if !response.status().is_success(){return Err(StatusCode::BAD_GATEWAY);}
 let payload:serde_json::Value=response.json().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let accounts=payload.get("accounts").and_then(serde_json::Value::as_array).ok_or(StatusCode::BAD_GATEWAY)?;
 let is_live=base=="https://api.ig.com/gateway/deal";
 let mut items=Vec::new();
 for account in accounts{
   let id=account.get("accountId").and_then(serde_json::Value::as_str).filter(|v|!v.is_empty()&&v.len()<=30).ok_or(StatusCode::BAD_GATEWAY)?;
   let name=account.get("accountName").and_then(serde_json::Value::as_str).unwrap_or(id);
   let account_type=account.get("accountType").and_then(serde_json::Value::as_str).unwrap_or("unknown");
   let currency=account.get("currencyIsoCode").and_then(serde_json::Value::as_str).unwrap_or("");
   let dealing=account.get("dealingEnabled").and_then(serde_json::Value::as_bool).unwrap_or(false);
   s.broker_accounts.update_one(doc!{"owner_uid":owner_uid,"broker_id":"ig","account_id":id},doc!{"$setOnInsert":{"owner_uid":owner_uid,"broker_id":"ig","account_id":&id,"account_name":&name,"account_type":if is_live{"live"}else{"demo"},"base_currency":currency,"status":"pending_verification","trading_enabled":false,"source":"ig_session_v3","created_at":DateTime::now()},"$set":{"oauth_authorized":true,"provider_account_type":account_type,"provider_dealing_enabled":dealing,"updated_at":DateTime::now()}},mongodb::options::UpdateOptions::builder().upsert(true).build()).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
   items.push(serde_json::json!({"broker_id":"ig","account_id":id,"name":name,"account_type":account_type,"currency":currency,"provider_dealing_enabled":dealing,"status":"pending_verification","trading_enabled":false}));
 }
 if items.is_empty(){return Err(StatusCode::NOT_FOUND);}
 Ok(Json(serde_json::json!({"items":items})))
}
async fn discover_ctrader_accounts(s:&AppState,owner_uid:&str,p:&Provider,access_token:&str)->Result<Json<serde_json::Value>,StatusCode>{
 use futures_util::SinkExt;
 use tokio_tungstenite::{connect_async,tungstenite::Message};
 let host=if p.ctrader_environment=="demo" {"demo.ctraderapi.com"} else {"live.ctraderapi.com"};
 let endpoint=format!("wss://{}:5036",host);
 let (mut socket,_)=tokio::time::timeout(std::time::Duration::from_secs(10),connect_async(endpoint)).await.map_err(|_|StatusCode::GATEWAY_TIMEOUT)?.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let auth=serde_json::json!({"clientMsgId":"qoin-app-auth","payloadType":2100,"payload":{"clientId":p.client_id,"clientSecret":p.client_secret}});
 socket.send(Message::Text(auth.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let auth_result=ctrader_receive_payload(&mut socket,2101).await?;
 if auth_result.get("errorCode").is_some(){return Err(StatusCode::BAD_GATEWAY);}
 let request=serde_json::json!({"clientMsgId":"qoin-account-list","payloadType":2149,"payload":{"accessToken":access_token}});
 socket.send(Message::Text(request.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let result=ctrader_receive_payload(&mut socket,2150).await?;
 let accounts=result.get("ctidTraderAccount").and_then(serde_json::Value::as_array).ok_or(StatusCode::BAD_GATEWAY)?;
 let permission=result.get("permissionScope").cloned().unwrap_or(serde_json::Value::Null);
 let permission_bson=mongodb::bson::to_bson(&permission).map_err(|_|StatusCode::BAD_GATEWAY)?;
 let mut items=Vec::new();
 for account in accounts {
   let id=account.get("ctidTraderAccountId").and_then(serde_json::Value::as_i64).map(|v|v.to_string()).or_else(||account.get("ctidTraderAccountId").and_then(serde_json::Value::as_str).map(str::to_owned)).filter(|v|!v.is_empty()&&v.len()<=32).ok_or(StatusCode::BAD_GATEWAY)?;
   let is_live=account.get("isLive").and_then(serde_json::Value::as_bool).ok_or(StatusCode::BAD_GATEWAY)?;
   if (is_live&&p.ctrader_environment!="live")||(!is_live&&p.ctrader_environment!="demo"){continue;}
   let login=account.get("traderLogin").map(|v|v.to_string()).unwrap_or_default();
   let broker_title=account.get("brokerTitleShort").and_then(serde_json::Value::as_str).unwrap_or("cTrader");
   let name=if login.is_empty(){format!("{} account {}",broker_title,id)}else{format!("{} · {}",broker_title,login)};
   s.broker_accounts.update_one(doc!{"owner_uid":owner_uid,"broker_id":"ctrader","account_id":&id},doc!{"$setOnInsert":{"owner_uid":owner_uid,"broker_id":"ctrader","account_id":&id,"account_name":&name,"broker_title":broker_title,"account_type":if is_live{"live"}else{"demo"},"status":"pending_verification","trading_enabled":false,"source":"ctrader_open_api_oauth","created_at":DateTime::now()},"$set":{"broker_title":broker_title,"oauth_authorized":true,"oauth_permission_scope":permission_bson.clone(),"updated_at":DateTime::now()}},mongodb::options::UpdateOptions::builder().upsert(true).build()).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
   items.push(serde_json::json!({"broker_id":"ctrader","account_id":id,"name":name,"broker_title":broker_title,"account_type":if is_live{"live"}else{"demo"},"permission_scope":permission.clone(),"status":"pending_verification","trading_enabled":false}));
 }
 if items.is_empty(){return Err(StatusCode::NOT_FOUND);}
 Ok(Json(serde_json::json!({"items":items})))
}

async fn ctrader_receive_payload<S>(socket:&mut tokio_tungstenite::WebSocketStream<S>,expected:u64)->Result<serde_json::Value,StatusCode>
where S:tokio::io::AsyncRead+tokio::io::AsyncWrite+Unpin {
 use futures_util::{SinkExt,StreamExt};
 use tokio_tungstenite::tungstenite::Message;
 loop {
   let message=tokio::time::timeout(std::time::Duration::from_secs(10),socket.next()).await.map_err(|_|StatusCode::GATEWAY_TIMEOUT)?.ok_or(StatusCode::BAD_GATEWAY)?.map_err(|_|StatusCode::BAD_GATEWAY)?;
   match message {
     Message::Text(text)=>{let value:serde_json::Value=serde_json::from_str(&text).map_err(|_|StatusCode::BAD_GATEWAY)?;let kind=value.get("payloadType").and_then(serde_json::Value::as_u64).ok_or(StatusCode::BAD_GATEWAY)?;if kind==2142{return Err(StatusCode::BAD_GATEWAY);}
     if kind==expected{return Ok(value.get("payload").cloned().unwrap_or(serde_json::Value::Null));}},
     Message::Ping(data)=>{socket.send(Message::Pong(data)).await.map_err(|_|StatusCode::BAD_GATEWAY)?;},
     Message::Close(_)=>return Err(StatusCode::BAD_GATEWAY),
     _=>{}
   }
 }
}
fn ctrader_scope_allows(scope:Option<&serde_json::Value>,require_trade_scope:bool)->bool{
 let trade=scope.and_then(serde_json::Value::as_i64)==Some(1)
   ||scope.and_then(serde_json::Value::as_str)==Some("SCOPE_TRADE");
 let view=scope.and_then(serde_json::Value::as_i64)==Some(0)
   ||scope.and_then(serde_json::Value::as_str)==Some("SCOPE_VIEW");
 if require_trade_scope{trade}else{trade||view}
}

/// Perform a bounded batch of account-scoped cTrader Open API requests on one
/// authenticated account WebSocket. Mutation callers must explicitly require
/// SCOPE_TRADE; read-only callers may use either view or trade permission.
pub(crate) async fn ctrader_market_data_batch(
 database:&mongodb::Database,
 http_client:&reqwest::Client,
 owner_uid:&str,
 account_id:&str,
 requests:Vec<(u64,serde_json::Value,u64)>,
 followup_event_type:Option<u64>,
 require_trade_scope:bool,
)->Result<Vec<serde_json::Value>,StatusCode>{
 if requests.is_empty()||requests.len()>16{return Err(StatusCode::BAD_REQUEST);}
 let linked=database.collection::<Document>("broker_accounts")
   .find_one(doc!{"owner_uid":owner_uid,"broker_id":"ctrader","account_id":account_id,"oauth_authorized":true},None)
   .await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 if linked.is_none(){return Err(StatusCode::UNAUTHORIZED);}
 let providers=registry()?;
 let provider=providers.get("ctrader").ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
 let token=access_token_for(database,http_client,owner_uid,"ctrader").await?;
 let account_numeric=account_id.parse::<u64>().map_err(|_|StatusCode::BAD_REQUEST)?;
 use futures_util::SinkExt;
 use tokio_tungstenite::{connect_async,tungstenite::Message};
 let host=if provider.ctrader_environment=="demo"{"demo.ctraderapi.com"}else{"live.ctraderapi.com"};
 let (mut socket,_)=tokio::time::timeout(std::time::Duration::from_secs(10),
   connect_async(format!("wss://{host}:5036"))).await
   .map_err(|_|StatusCode::GATEWAY_TIMEOUT)?.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let app_auth=serde_json::json!({"clientMsgId":"qoin-market-app-auth","payloadType":2100,
   "payload":{"clientId":provider.client_id,"clientSecret":provider.client_secret}});
 socket.send(Message::Text(app_auth.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let _=ctrader_receive_payload(&mut socket,2101).await?;
 let accounts_request=serde_json::json!({"clientMsgId":"qoin-market-account-list","payloadType":2149,
   "payload":{"accessToken":token}});
 socket.send(Message::Text(accounts_request.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let accounts_response=ctrader_receive_payload(&mut socket,2150).await?;
 let scope=accounts_response.get("permissionScope");
 if !ctrader_scope_allows(scope,require_trade_scope){return Err(StatusCode::UNAUTHORIZED);}
 let expected_live=provider.ctrader_environment=="live";
 let accounts=accounts_response.get("ctidTraderAccount").and_then(serde_json::Value::as_array)
   .ok_or(StatusCode::BAD_GATEWAY)?;
 let account_found=accounts.iter().any(|account|{
   let id=account.get("ctidTraderAccountId").and_then(serde_json::Value::as_u64)
     .map(|value|value.to_string())
     .or_else(||account.get("ctidTraderAccountId").and_then(serde_json::Value::as_i64).map(|value|value.to_string()))
     .or_else(||account.get("ctidTraderAccountId").and_then(serde_json::Value::as_str).map(str::to_owned));
   id.as_deref()==Some(account_id)
     &&account.get("isLive").and_then(serde_json::Value::as_bool)==Some(expected_live)
 });
 if !account_found{return Err(StatusCode::UNAUTHORIZED);}
 let account_auth=serde_json::json!({"clientMsgId":"qoin-market-account-auth","payloadType":2102,
   "payload":{"ctidTraderAccountId":account_numeric,"accessToken":token}});
 socket.send(Message::Text(account_auth.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let account_result=ctrader_receive_payload(&mut socket,2103).await?;
 let authorized_id=account_result.get("ctidTraderAccountId").and_then(serde_json::Value::as_u64);
 if authorized_id!=Some(account_numeric){return Err(StatusCode::UNAUTHORIZED);}
 let mut results=Vec::with_capacity(requests.len()+if followup_event_type.is_some(){1}else{0});
 for (index,(request_type,payload,response_type)) in requests.into_iter().enumerate(){
   let request=serde_json::json!({"clientMsgId":format!("qoin-market-{request_type}-{index}"),
     "payloadType":request_type,"payload":payload});
   socket.send(Message::Text(request.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
   results.push(ctrader_receive_payload(&mut socket,response_type).await?);
 }
 if let Some(event_type)=followup_event_type {
   // Spot bid and ask are independently optional in the official protocol.
   // Merge incremental updates for this single-symbol fallback subscription.
   let mut merged=serde_json::Map::new();
   let mut have_bid=false;
   let mut have_ask=false;
   for _ in 0..20 {
     let event=ctrader_receive_payload(&mut socket,event_type).await?;
     if let Some(object)=event.as_object(){
       for (key,value) in object {
         if matches!(key.as_str(),"ctidTraderAccountId"|"symbolId"|"timestamp"|"bid"|"ask")
           && !value.is_null() {
           merged.insert(key.clone(),value.clone());
         }
       }
       have_bid=merged.get("bid").is_some_and(|value|!value.is_null());
       have_ask=merged.get("ask").is_some_and(|value|!value.is_null());
       if have_bid&&have_ask{break;}
     }
   }
   if !have_bid||!have_ask{return Err(StatusCode::BAD_GATEWAY);}
   results.push(serde_json::Value::Object(merged));
 }
 Ok(results)
}

/// Maintain one native cTrader WebSocket per owner/environment while
/// multiplexing the owner's authorized subaccounts and their changing symbol sets.
pub(crate) async fn ctrader_quote_stream(
 database:&mongodb::Database,
 http_client:&reqwest::Client,
 owner_uid:&str,
 mut subscriptions:tokio::sync::watch::Receiver<Vec<(String,Vec<i64>,i64)>>,
 quotes:tokio::sync::mpsc::Sender<serde_json::Value>,
)->Result<(),StatusCode>{
 let providers=registry()?;
 let provider=providers.get("ctrader").ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
 let token=access_token_for(database,http_client,owner_uid,"ctrader").await?;
 use futures_util::{SinkExt,StreamExt};
 use tokio_tungstenite::{connect_async,tungstenite::Message};
 let host=if provider.ctrader_environment=="demo"{"demo.ctraderapi.com"}else{"live.ctraderapi.com"};
 let (mut socket,_)=tokio::time::timeout(std::time::Duration::from_secs(10),
   connect_async(format!("wss://{host}:5036"))).await
   .map_err(|_|StatusCode::GATEWAY_TIMEOUT)?.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let app_auth=serde_json::json!({"clientMsgId":"qoin-live-app-auth","payloadType":2100,
   "payload":{"clientId":provider.client_id,"clientSecret":provider.client_secret}});
 socket.send(Message::Text(app_auth.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let app_result=ctrader_receive_payload(&mut socket,2101).await?;
 if app_result.get("errorCode").is_some(){return Err(StatusCode::UNAUTHORIZED);}
 let accounts_request=serde_json::json!({"clientMsgId":"qoin-live-account-list","payloadType":2149,
   "payload":{"accessToken":token}});
 socket.send(Message::Text(accounts_request.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let accounts_response=ctrader_receive_payload(&mut socket,2150).await?;
 let scope=accounts_response.get("permissionScope");
 let permitted_scope=scope.and_then(serde_json::Value::as_i64).is_some_and(|value|value==0||value==1)
   ||scope.and_then(serde_json::Value::as_str).is_some_and(|value|value=="SCOPE_VIEW"||value=="SCOPE_TRADE");
 if !permitted_scope{return Err(StatusCode::UNAUTHORIZED);}
 let expected_live=provider.ctrader_environment=="live";
 let accounts=accounts_response.get("ctidTraderAccount").and_then(serde_json::Value::as_array)
   .ok_or(StatusCode::BAD_GATEWAY)?;
 let account_allowed=|account_id:&str|accounts.iter().any(|account|{
   let id=account.get("ctidTraderAccountId").and_then(serde_json::Value::as_u64)
     .map(|value|value.to_string())
     .or_else(||account.get("ctidTraderAccountId").and_then(serde_json::Value::as_i64).map(|value|value.to_string()))
     .or_else(||account.get("ctidTraderAccountId").and_then(serde_json::Value::as_str).map(str::to_owned));
   id.as_deref()==Some(account_id)
     &&account.get("isLive").and_then(serde_json::Value::as_bool)==Some(expected_live)
 });
 let mut authenticated=std::collections::HashSet::<String>::new();
 let mut active=std::collections::HashMap::<String,Vec<i64>>::new();
 let mut last_requested=tokio::time::Instant::now();
 let mut heartbeat=tokio::time::interval(std::time::Duration::from_secs(10));
 let mut liveness=tokio::time::interval(std::time::Duration::from_secs(30));
 loop{
   let now_ms=chrono::Utc::now().timestamp_millis();
   let desired=subscriptions.borrow().iter()
     .filter(|entry|entry.2>0&&now_ms.saturating_sub(entry.2)<=120_000)
     .map(|entry|(entry.0.clone(),entry.1.clone()))
     .collect::<std::collections::HashMap<_,_>>();

   for account_id in desired.keys(){
     if authenticated.contains(account_id){continue;}
     let linked=database.collection::<Document>("broker_accounts")
       .find_one(doc!{"owner_uid":owner_uid,"broker_id":"ctrader","account_id":account_id,"oauth_authorized":true},None)
       .await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
     if linked.is_none()||!account_allowed(account_id){return Err(StatusCode::UNAUTHORIZED);}
     let account_numeric=account_id.parse::<u64>().map_err(|_|StatusCode::BAD_REQUEST)?;
     let account_auth=serde_json::json!({"clientMsgId":format!("qoin-live-account-auth-{account_id}"),
       "payloadType":2102,"payload":{"ctidTraderAccountId":account_numeric,"accessToken":token}});
     socket.send(Message::Text(account_auth.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
     let result=ctrader_receive_payload(&mut socket,2103).await?;
     if result.get("ctidTraderAccountId").and_then(serde_json::Value::as_u64)!=Some(account_numeric){
       return Err(StatusCode::UNAUTHORIZED);
     }
     authenticated.insert(account_id.clone());
   }

   let account_ids=active.keys().chain(desired.keys()).cloned().collect::<std::collections::HashSet<_>>();
   for account_id in account_ids{
     let old=active.get(&account_id).cloned().unwrap_or_default();
     let next=desired.get(&account_id).cloned().unwrap_or_default();
     if old==next{continue;}
     let numeric=account_id.parse::<u64>().map_err(|_|StatusCode::BAD_REQUEST)?;
     if !old.is_empty(){
       let unsubscribe=serde_json::json!({"clientMsgId":format!("qoin-live-unsubscribe-{account_id}"),
         "payloadType":2129,"payload":{"ctidTraderAccountId":numeric,"symbolId":old}});
       socket.send(Message::Text(unsubscribe.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
       let _=ctrader_receive_payload(&mut socket,2130).await?;
     }
     if !next.is_empty(){
       let subscribe=serde_json::json!({"clientMsgId":format!("qoin-live-subscribe-{account_id}"),
         "payloadType":2127,"payload":{"ctidTraderAccountId":numeric,"symbolId":next,"subscribeToSpotTimestamp":true}});
       socket.send(Message::Text(subscribe.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
       let _=ctrader_receive_payload(&mut socket,2128).await?;
       active.insert(account_id.clone(),next);
     }else{
       active.remove(&account_id);
     }
   }

   tokio::select!{
     changed=subscriptions.changed()=>{
       if changed.is_err(){return Ok(());}
       last_requested=tokio::time::Instant::now();
     }
     _=heartbeat.tick()=>{
       let heartbeat=serde_json::json!({"payloadType":51,"payload":{}});
       socket.send(Message::Text(heartbeat.to_string())).await.map_err(|_|StatusCode::BAD_GATEWAY)?;
     }
     _=liveness.tick()=>{
       if last_requested.elapsed()>std::time::Duration::from_secs(120){return Ok(());}
     }
     message=socket.next()=>match message{
       Some(Ok(Message::Text(text)))=>{
         let value:serde_json::Value=serde_json::from_str(&text).map_err(|_|StatusCode::BAD_GATEWAY)?;
         let kind=value.get("payloadType").and_then(serde_json::Value::as_u64).ok_or(StatusCode::BAD_GATEWAY)?;
         if kind==2142{return Err(StatusCode::BAD_GATEWAY);}
         if kind==2131{
           let payload=value.get("payload").cloned().unwrap_or(serde_json::Value::Null);
           let event_account=payload.get("ctidTraderAccountId").and_then(serde_json::Value::as_u64)
             .map(|value|value.to_string())
             .or_else(||payload.get("ctidTraderAccountId").and_then(serde_json::Value::as_str).map(str::to_owned));
           let symbol_id=payload.get("symbolId").and_then(serde_json::Value::as_i64)
             .or_else(||payload.get("symbolId").and_then(serde_json::Value::as_str).and_then(|v|v.parse::<i64>().ok()));
           if let (Some(account_id),Some(symbol_id))=(event_account,symbol_id){
             if active.get(&account_id).is_some_and(|symbols|symbols.contains(&symbol_id)){
               quotes.send(payload).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
             }
           }
         }
       }
       Some(Ok(Message::Ping(data)))=>socket.send(Message::Pong(data)).await.map_err(|_|StatusCode::BAD_GATEWAY)?,
       Some(Ok(Message::Close(_)))|None=>return Err(StatusCode::BAD_GATEWAY),
       Some(Err(_))=>return Err(StatusCode::BAD_GATEWAY),
       _=>{}
     }
   }
 }
}

/// One read-only cTrader request, optionally followed by its first native event.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ctrader_market_data_request(
 database:&mongodb::Database,
 http_client:&reqwest::Client,
 owner_uid:&str,
 account_id:&str,
 request_payload_type:u64,
 request_payload:serde_json::Value,
 expected_response_type:u64,
 followup_event_type:Option<u64>,
)->Result<serde_json::Value,StatusCode>{
 let mut results=ctrader_market_data_batch(database,http_client,owner_uid,account_id,
   vec![(request_payload_type,request_payload,expected_response_type)],followup_event_type,false).await?;
 if followup_event_type.is_some(){results.pop().ok_or(StatusCode::BAD_GATEWAY)}
 else{results.into_iter().next().ok_or(StatusCode::BAD_GATEWAY)}
}

/// Native cTrader mutation request. Unlike the market-data helper, this
/// requires the OAuth grant to carry SCOPE_TRADE before any payload is sent.
#[allow(dead_code)] // Kept for the later live cTrader execution integration.
pub(crate) async fn ctrader_trade_request(
 database:&mongodb::Database,
 http_client:&reqwest::Client,
 owner_uid:&str,
 account_id:&str,
 request_payload_type:u64,
 request_payload:serde_json::Value,
 expected_response_type:u64,
)->Result<serde_json::Value,StatusCode>{
 let mut results=ctrader_market_data_batch(
   database,http_client,owner_uid,account_id,
   vec![(request_payload_type,request_payload,expected_response_type)],
   None,true,
 ).await?;
 results.pop().ok_or(StatusCode::BAD_GATEWAY)
}

/// Returns a provider access token to a trusted backend adapter. Expiring grants
/// are refreshed server-side and the rotated token set is re-encrypted before use.
/// Obtain short-lived CST/XST tokens for the official IG Lightstreamer feed.
pub(crate) async fn ig_stream_credentials(
    database: &mongodb::Database, http_client: &reqwest::Client,
    owner_uid: &str, account_id: &str,
) -> Result<(String, String, String), StatusCode> {
    let linked = database.collection::<Document>("broker_accounts")
        .find_one(doc! { "owner_uid": owner_uid, "broker_id": "ig", "account_id": account_id, "oauth_authorized": true }, None)
        .await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if linked.is_none() { return Err(StatusCode::UNAUTHORIZED); }
    let token = access_token_for(database, http_client, owner_uid, "ig").await?;
    let (api_key, base) = ig_session_api_context(database, owner_uid).await?;
    let response = http_client.get(format!("{}/session?fetchSessionTokens=true", base.trim_end_matches('/')))
        .header("X-IG-API-KEY", api_key)
        .header("Authorization", format!("Bearer {token}"))
        .header("Version", "1")
        .header("Accept", "application/json; charset=UTF-8")
        .send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    if !response.status().is_success() { return Err(StatusCode::UNAUTHORIZED); }
    let cst = response.headers().get("CST").and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty() && value.len() <= 4096)
        .ok_or(StatusCode::BAD_GATEWAY)?.to_owned();
    let xst = response.headers().get("X-SECURITY-TOKEN").and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty() && value.len() <= 4096)
        .ok_or(StatusCode::BAD_GATEWAY)?.to_owned();
    let payload: serde_json::Value = response.json().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    let endpoint = payload.get("lightstreamerEndpoint").and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 2048).ok_or(StatusCode::BAD_GATEWAY)?;
    let parsed = url::Url::parse(endpoint).map_err(|_| StatusCode::BAD_GATEWAY)?;
    if !matches!(parsed.scheme(), "https" | "wss") || parsed.host_str().is_none()
        || !parsed.username().is_empty() || parsed.password().is_some()
        || parsed.query().is_some() || parsed.fragment().is_some()
    { return Err(StatusCode::BAD_GATEWAY); }
    Ok((endpoint.to_owned(), cst, xst))
}

pub(crate) async fn ig_session_api_context(database:&mongodb::Database,owner_uid:&str)->Result<(String,String),StatusCode>{
 let record=database.collection::<Document>("broker_oauth_connections").find_one(doc!{"owner_uid":owner_uid,"broker_id":"ig","status":"authorized"},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::UNAUTHORIZED)?;
 let nonce=URL_SAFE_NO_PAD.decode(record.get_str("nonce").map_err(|_|StatusCode::UNAUTHORIZED)?).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let encrypted=URL_SAFE_NO_PAD.decode(record.get_str("encrypted_tokens").map_err(|_|StatusCode::UNAUTHORIZED)?).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let key_raw=std::env::var("QOIN_BROKER_OAUTH_TOKEN_KEY").map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let key=URL_SAFE_NO_PAD.decode(&key_raw).or_else(|_|STANDARD.decode(&key_raw)).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 if key.len()!=32||nonce.len()!=12{return Err(StatusCode::SERVICE_UNAVAILABLE);}
 use aes_gcm::{aead::{Aead,KeyInit},Aes256Gcm,Nonce};
 let cipher=Aes256Gcm::new_from_slice(&key).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let plain=cipher.decrypt(Nonce::from_slice(&nonce),encrypted.as_ref()).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let tokens:serde_json::Value=serde_json::from_slice(&plain).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let api_key=tokens.get("api_key").and_then(serde_json::Value::as_str).filter(|v|!v.is_empty()).ok_or(StatusCode::UNAUTHORIZED)?.to_owned();
 let base=tokens.get("base_url").and_then(serde_json::Value::as_str).filter(|v|matches!(*v,"https://api.ig.com/gateway/deal"|"https://demo-api.ig.com/gateway/deal")).ok_or(StatusCode::SERVICE_UNAVAILABLE)?.to_owned();
 Ok((api_key,base))
}

pub(crate) async fn access_token(s:&AppState,owner_uid:&str,broker_id:&str)->Result<String,StatusCode>{
 access_token_for(&s.database,&s.http_client,owner_uid,broker_id).await
}

pub(crate) async fn access_token_for(database:&mongodb::Database,http_client:&reqwest::Client,owner_uid:&str,broker_id:&str)->Result<String,StatusCode>{
 use aes_gcm::{aead::{Aead,KeyInit},Aes256Gcm,Nonce};
 let c=database.collection::<Document>("broker_oauth_connections");
 let record=c.find_one(doc!{"owner_uid":owner_uid,"broker_id":broker_id,"status":"authorized"},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::UNAUTHORIZED)?;
 let expires=record.get_i64("expires_at_ms").unwrap_or(0);
 let nonce=URL_SAFE_NO_PAD.decode(record.get_str("nonce").map_err(|_|StatusCode::UNAUTHORIZED)?).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let ciphertext=URL_SAFE_NO_PAD.decode(record.get_str("encrypted_tokens").map_err(|_|StatusCode::UNAUTHORIZED)?).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let key_raw=std::env::var("QOIN_BROKER_OAUTH_TOKEN_KEY").map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let key=URL_SAFE_NO_PAD.decode(&key_raw).or_else(|_|STANDARD.decode(&key_raw)).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 if key.len()!=32||nonce.len()!=12{return Err(StatusCode::SERVICE_UNAVAILABLE);}
 let cipher=Aes256Gcm::new_from_slice(&key).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let plaintext=cipher.decrypt(Nonce::from_slice(&nonce),ciphertext.as_ref()).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let tokens:serde_json::Value=serde_json::from_slice(&plaintext).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let current=tokens.get("access_token").and_then(|v|v.as_str()).filter(|v|!v.is_empty()).ok_or(StatusCode::UNAUTHORIZED)?.to_owned();
 if expires>now_ms()+60_000{return Ok(current);}
 let refresh=tokens.get("refresh_token").and_then(|v|v.as_str()).filter(|v|!v.is_empty()).ok_or(StatusCode::UNAUTHORIZED)?.to_owned();
 if broker_id=="ig" {
   let api_key=tokens.get("api_key").and_then(serde_json::Value::as_str).filter(|v|!v.is_empty()).ok_or(StatusCode::UNAUTHORIZED)?;
   let base=tokens.get("base_url").and_then(serde_json::Value::as_str).filter(|v|matches!(*v,"https://api.ig.com/gateway/deal"|"https://demo-api.ig.com/gateway/deal")).ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
   let response=http_client.post(format!("{}/session/refresh-token",base)).header("X-IG-API-KEY",api_key).header("Version","1").json(&serde_json::json!({"refresh_token":refresh})).send().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
   if !response.status().is_success(){c.update_one(doc!{"owner_uid":owner_uid,"broker_id":"ig"},doc!{"$set":{"status":"reauthorization_required","refresh_failed_at":DateTime::now()}},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;return Err(StatusCode::UNAUTHORIZED);}
   let renewed:serde_json::Value=response.json().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
   let access=renewed.get("access_token").and_then(serde_json::Value::as_str).filter(|v|!v.is_empty()).ok_or(StatusCode::BAD_GATEWAY)?.to_owned();
   let refresh_new=renewed.get("refresh_token").and_then(serde_json::Value::as_str).unwrap_or(&refresh).to_owned();
   let duration=json_i64(renewed.get("expires_in"),60).clamp(1,86400);
   let rotated=serde_json::json!({"access_token":access,"refresh_token":refresh_new,"token_type":"Bearer","api_key":api_key,"base_url":base});
   let plain=serde_json::to_vec(&rotated).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
   let mut nonce_new=[0u8;12];OsRng.fill_bytes(&mut nonce_new);
   let encrypted=cipher.encrypt(Nonce::from_slice(&nonce_new),plain.as_ref()).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
   c.update_one(doc!{"owner_uid":owner_uid,"broker_id":"ig"},doc!{"$set":{"encrypted_tokens":URL_SAFE_NO_PAD.encode(encrypted),"nonce":URL_SAFE_NO_PAD.encode(nonce_new),"expires_at_ms":now_ms()+duration*1000,"updated_at":DateTime::now(),"status":"authorized"}},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
   return Ok(access);
 }
 let p=registry()?.remove(broker_id).ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
 let mut form=vec![("grant_type","refresh_token".to_owned()),("refresh_token",refresh.clone()),("client_id",p.client_id.clone())];
 if matches!(p.client_auth.as_str(),"post"|"query"){form.push(("client_secret",p.client_secret.clone()));}
 let mut request=if p.token_method=="get"{http_client.get(&p.token_url).query(&form)}else{http_client.post(&p.token_url).form(&form)};
 if p.client_auth=="basic"{request=request.basic_auth(&p.client_id,Some(&p.client_secret));}
 let response=request.send().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 if !response.status().is_success(){c.update_one(doc!{"owner_uid":owner_uid,"broker_id":broker_id},doc!{"$set":{"status":"reauthorization_required","refresh_failed_at":DateTime::now()}},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;return Err(StatusCode::UNAUTHORIZED);}
 let renewed:serde_json::Value=response.json().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let access=renewed.get(&p.access_token_field).and_then(|v|v.as_str()).filter(|v|!v.is_empty()).ok_or(StatusCode::BAD_GATEWAY)?.to_owned();
 let refresh_new=renewed.get(&p.refresh_token_field).and_then(|v|v.as_str()).unwrap_or(&refresh).to_owned();
 let token_type=renewed.get("token_type").and_then(|v|v.as_str()).unwrap_or("Bearer").to_owned();
 let duration=json_i64(renewed.get(&p.expires_in_field),3600).clamp(60,31_536_000);
 let plain=serde_json::to_vec(&serde_json::json!({"access_token":access,"refresh_token":refresh_new,"token_type":token_type})).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
 let mut nonce_new=[0u8;12];OsRng.fill_bytes(&mut nonce_new);
 let encrypted=cipher.encrypt(Nonce::from_slice(&nonce_new),plain.as_ref()).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
 c.update_one(doc!{"owner_uid":owner_uid,"broker_id":broker_id},doc!{"$set":{"encrypted_tokens":URL_SAFE_NO_PAD.encode(encrypted),"nonce":URL_SAFE_NO_PAD.encode(nonce_new),"expires_at_ms":now_ms()+duration*1000,"updated_at":DateTime::now(),"status":"authorized"}},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 Ok(access)
}


#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct IgSessionConnectRequest { pub identifier:String, pub password:String, pub api_key:String, #[serde(default="default_ig_environment")] pub environment:String }
fn default_ig_environment()->String{"demo".into()}
fn json_i64(value:Option<&serde_json::Value>,default:i64)->i64{value.and_then(|v|v.as_i64().or_else(||v.as_str().and_then(|s|s.parse::<i64>().ok()))).unwrap_or(default)}

/// IG's official session-v3 flow returns OAuth access/refresh tokens; credentials are never persisted.
pub(crate) async fn connect_ig_session_v3(State(s):State<AppState>,headers:HeaderMap,Json(mut input):Json<IgSessionConnectRequest>)->Result<Json<serde_json::Value>,StatusCode>{
 let (owner_uid,_)=owner(&s,&headers).await?;
 if input.identifier.is_empty()||input.identifier.len()>30||!input.identifier.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_')||input.password.is_empty()||input.password.len()>350||input.api_key.is_empty()||input.api_key.len()>512||!matches!(input.environment.as_str(),"live"|"demo"){return Err(StatusCode::BAD_REQUEST);}
 let base=if input.environment=="live"{"https://api.ig.com/gateway/deal"}else{"https://demo-api.ig.com/gateway/deal"};
 use zeroize::Zeroize;
 let response_result=s.http_client.post(format!("{}/session",base)).header("X-IG-API-KEY",&input.api_key).header("Version","3").header("Accept","application/json; charset=UTF-8").json(&serde_json::json!({"identifier":&input.identifier,"password":&input.password})).send().await;
 input.password.zeroize();
 let response=response_result.map_err(|_|StatusCode::BAD_GATEWAY)?;
 if !response.status().is_success(){tracing::warn!(status=%response.status(),"IG session-v3 authentication rejected");return Err(StatusCode::UNAUTHORIZED);}
 let payload:serde_json::Value=response.json().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let oauth=payload.get("oauthToken").ok_or(StatusCode::BAD_GATEWAY)?;
 let access=oauth.get("access_token").and_then(serde_json::Value::as_str).filter(|v|!v.is_empty()).ok_or(StatusCode::BAD_GATEWAY)?;
 let refresh=oauth.get("refresh_token").and_then(serde_json::Value::as_str).filter(|v|!v.is_empty()).ok_or(StatusCode::BAD_GATEWAY)?;
 let expires=json_i64(oauth.get("expires_in"),60).clamp(1,86400);
 let mut token_set=serde_json::json!({"access_token":access,"refresh_token":refresh,"token_type":"Bearer","api_key":&input.api_key,"base_url":base});
 input.api_key.zeroize();
 let key_raw=std::env::var("QOIN_BROKER_OAUTH_TOKEN_KEY").map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let key=URL_SAFE_NO_PAD.decode(&key_raw).or_else(|_|STANDARD.decode(&key_raw)).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 if key.len()!=32{return Err(StatusCode::SERVICE_UNAVAILABLE);}
 use aes_gcm::{aead::{Aead,KeyInit},Aes256Gcm,Nonce};
 let cipher=Aes256Gcm::new_from_slice(&key).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let plaintext=zeroize::Zeroizing::new(serde_json::to_vec(&token_set).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?);
 if let Some(serde_json::Value::String(secret))=token_set.get_mut("api_key"){secret.zeroize();}
 drop(token_set);
 let mut nonce=[0u8;12];OsRng.fill_bytes(&mut nonce);
 let encrypted=cipher.encrypt(Nonce::from_slice(&nonce),plaintext.as_ref()).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
 s.database.collection::<Document>("broker_oauth_connections").update_one(doc!{"owner_uid":&owner_uid,"broker_id":"ig"},doc!{"$set":{"owner_uid":&owner_uid,"broker_id":"ig","encrypted_tokens":URL_SAFE_NO_PAD.encode(encrypted),"nonce":URL_SAFE_NO_PAD.encode(nonce),"token_encryption":"AES-256-GCM","expires_at_ms":now_ms()+expires*1000,"status":"authorized","auth_method":"ig_session_v3","environment":&input.environment,"updated_at":DateTime::now()},"$setOnInsert":{"created_at":DateTime::now()}},Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let accounts=payload.get("accounts").and_then(serde_json::Value::as_array).ok_or(StatusCode::BAD_GATEWAY)?;
 let mut items=Vec::new();
 for account in accounts{
   let id=account.get("accountId").and_then(serde_json::Value::as_str).filter(|v|!v.is_empty()&&v.len()<=30).ok_or(StatusCode::BAD_GATEWAY)?;
   let name=account.get("accountName").and_then(serde_json::Value::as_str).unwrap_or(id);
   let account_type=account.get("accountType").and_then(serde_json::Value::as_str).unwrap_or("unknown");
   let currency=account.get("currencyIsoCode").and_then(serde_json::Value::as_str).unwrap_or("");
   let dealing_enabled=account.get("dealingEnabled").and_then(serde_json::Value::as_bool).unwrap_or(false);
   s.broker_accounts.update_one(doc!{"owner_uid":&owner_uid,"broker_id":"ig","account_id":id},doc!{"$setOnInsert":{"owner_uid":&owner_uid,"broker_id":"ig","account_id":id,"account_name":name,"account_type":if input.environment=="live"{"live"}else{"demo"},"base_currency":currency,"status":"pending_verification","trading_enabled":false,"source":"ig_session_v3","created_at":DateTime::now()},"$set":{"oauth_authorized":true,"provider_account_type":account_type,"provider_dealing_enabled":dealing_enabled,"updated_at":DateTime::now()}},mongodb::options::UpdateOptions::builder().upsert(true).build()).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
   items.push(serde_json::json!({"broker_id":"ig","account_id":id,"name":name,"account_type":account_type,"currency":currency,"provider_dealing_enabled":dealing_enabled,"status":"pending_verification","trading_enabled":false}));
 }
 if items.is_empty(){return Err(StatusCode::NOT_FOUND);}
 Ok(Json(serde_json::json!({"items":items,"auth_method":"ig_session_v3"})))
}
#[derive(Deserialize)]
pub(crate) struct AccountsQuery { pub broker_id:String }

/// Provider-configured account discovery. JSON pointers are explicit per
/// provider so a generic vault never guesses account ownership or field names.
pub(crate) async fn discover_accounts(State(s):State<AppState>,headers:HeaderMap,Query(q):Query<AccountsQuery>)->Result<Json<serde_json::Value>,StatusCode>{
 let (owner_uid,_)=owner(&s,&headers).await?;
 if !valid_id(&q.broker_id){return Err(StatusCode::BAD_REQUEST);}
 if q.broker_id=="ig"{return discover_ig_accounts(&s,&owner_uid).await;}
 let providers=registry()?;let p=providers.get(&q.broker_id).ok_or(StatusCode::NOT_FOUND)?;
 let token=access_token(&s,&owner_uid,&q.broker_id).await?;
 if q.broker_id=="ctrader"{return discover_ctrader_accounts(&s,&owner_uid,p,&token).await;}
 let endpoint=p.accounts_url.as_ref().ok_or(StatusCode::NOT_IMPLEMENTED)?;
 let response=s.http_client.get(endpoint).bearer_auth(token).send().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 if !response.status().is_success(){return Err(StatusCode::BAD_GATEWAY);}
 let payload:serde_json::Value=response.json().await.map_err(|_|StatusCode::BAD_GATEWAY)?;
 let rows=payload.pointer(p.accounts_path.as_deref().unwrap_or("/accounts"))
   .and_then(serde_json::Value::as_array).ok_or(StatusCode::BAD_GATEWAY)?;
 let id_path=p.account_id_path.as_deref().unwrap_or("/id");
 let name_path=p.account_name_path.as_deref().unwrap_or("/name");
 let mut items=Vec::new();
 for row in rows{
   let Some(id)=row.pointer(id_path).and_then(json_scalar_string).filter(|v|!v.is_empty()&&v.len()<=128) else{continue;};
   let name=row.pointer(name_path).and_then(json_scalar_string).unwrap_or_else(||id.clone());
   let account_type=p.account_type_path.as_deref().and_then(|path|row.pointer(path)).and_then(serde_json::Value::as_str).unwrap_or("unknown");
   let currency=p.account_currency_path.as_deref().and_then(|path|row.pointer(path)).and_then(serde_json::Value::as_str).unwrap_or("");
   s.broker_accounts.update_one(
     doc!{"owner_uid":&owner_uid,"broker_id":&q.broker_id,"account_id":&id},
     doc!{"$setOnInsert":{"owner_uid":&owner_uid,"broker_id":&q.broker_id,"account_id":&id,"account_name":&name,"account_type":account_type,"base_currency":currency,"status":"pending_verification","trading_enabled":false,"source":"broker_oauth_account_discovery","created_at":DateTime::now()},"$set":{"oauth_authorized":true,"updated_at":DateTime::now()}},
     mongodb::options::UpdateOptions::builder().upsert(true).build()
   ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
   items.push(serde_json::json!({"broker_id":q.broker_id,"account_id":id,"name":name,"status":"pending_verification","trading_enabled":false}));
 }
 if items.is_empty(){return Err(StatusCode::NOT_FOUND);}
 Ok(Json(serde_json::json!({"items":items})))
}

#[cfg(test)]
mod ctrader_scope_tests {
 use super::ctrader_scope_allows;
 #[test]
 fn ctrader_trade_requests_reject_view_only_and_unknown_scopes(){
  let view=serde_json::json!("SCOPE_VIEW");
  let trade=serde_json::json!("SCOPE_TRADE");
  let unknown=serde_json::json!("SCOPE_NONE");
  assert!(ctrader_scope_allows(Some(&view),false));
  assert!(!ctrader_scope_allows(Some(&view),true));
  assert!(ctrader_scope_allows(Some(&trade),false));
  assert!(ctrader_scope_allows(Some(&trade),true));
  assert!(!ctrader_scope_allows(Some(&unknown),false));
  assert!(!ctrader_scope_allows(None,true));
 }
}


#[cfg(test)]
mod ctrader_permission_scope_tests {
    use super::ctrader_scope_allows;

    #[test]
    fn view_scope_allows_market_data_but_never_trading() {
        let view = serde_json::json!("SCOPE_VIEW");
        let trade = serde_json::json!("SCOPE_TRADE");
        let numeric_view = serde_json::json!(0);
        let numeric_trade = serde_json::json!(1);
        assert!(ctrader_scope_allows(Some(&view), false));
        assert!(!ctrader_scope_allows(Some(&view), true));
        assert!(ctrader_scope_allows(Some(&trade), false));
        assert!(ctrader_scope_allows(Some(&trade), true));
        assert!(ctrader_scope_allows(Some(&numeric_view), false));
        assert!(!ctrader_scope_allows(Some(&numeric_view), true));
        assert!(ctrader_scope_allows(Some(&numeric_trade), false));
        assert!(ctrader_scope_allows(Some(&numeric_trade), true));
        assert!(!ctrader_scope_allows(None, false));
        assert!(!ctrader_scope_allows(Some(&serde_json::json!("unknown")), false));
    }
}
