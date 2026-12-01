use axum::{extract::State,http::{HeaderMap,StatusCode},Json};
use mongodb::bson::{doc,DateTime};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::env;
use crate::handlers::{ensure_user_record,qoin_uid_from_headers};
use crate::models::AppState;

async fn current_user(s:&AppState,h:&HeaderMap)->Result<String,StatusCode>{
 let uid=qoin_uid_from_headers(s.identity_verifier.as_ref(),h).await?;
 ensure_user_record(&s.users,&uid).await?;Ok(uid)
}
#[derive(Deserialize)]pub(super) struct MarkRead{notification_ids:Option<Vec<String>>}
#[derive(Deserialize,Serialize)]pub(super) struct Preferences{market_alerts:bool,security_alerts:bool,system_alerts:bool}
#[derive(Debug,Deserialize)]pub(super) struct ClientEvent{event_id:String,symbol:String,title:String,body:String,kind:String,details:String}

pub(super) async fn record_client_event(State(s):State<AppState>,headers:HeaderMap,Json(p):Json<ClientEvent>)->Result<Json<Value>,StatusCode>{
 let uid=current_user(&s,&headers).await?;let event_id=p.event_id.trim();let symbol=p.symbol.trim();
 if event_id.is_empty()||event_id.len()>200||symbol.is_empty()||symbol.len()>32||p.title.trim().is_empty()||p.title.len()>200||p.body.len()>1000||p.details.len()>20_000||!matches!(p.kind.as_str(),"signal"|"liquidation"){return Err(StatusCode::BAD_REQUEST)}
 let filter=doc!{"user_id":&uid,"event_id":event_id};
 let update=doc!{"$setOnInsert":{"user_id":&uid,"event_id":event_id,"symbol":symbol,"title":p.title.trim(),"body":p.body,"notification_type":&p.kind,"details":p.details,"is_read":false,"created_at":DateTime::now()}};
 s.notifications.update_one(filter.clone(),update,mongodb::options::UpdateOptions::builder().upsert(true).build()).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let record=s.notifications.find_one(filter,None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
 let id=record.get_object_id("_id").map(|v|v.to_hex()).unwrap_or_default();Ok(Json(json!({"success":true,"id":id,"event_id":event_id})))
}
pub(super) async fn list(State(s):State<AppState>,h:HeaderMap)->Result<Json<Value>,StatusCode>{
 let uid=current_user(&s,&h).await?;let mut cursor=s.notifications.find(doc!{"user_id":&uid},mongodb::options::FindOptions::builder().sort(doc!{"created_at":-1}).limit(50).build()).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let mut items=Vec::new();use futures_util::TryStreamExt;
 while let Some(mut d)=cursor.try_next().await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?{let id=d.get_object_id("_id").map(|v|v.to_hex()).unwrap_or_default();d.remove("_id");d.remove("user_id");if let Ok(created)=d.get_datetime("created_at"){d.insert("created_at",created.to_string());}let mut value=mongodb::bson::from_document::<Value>(d).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;if let Some(object)=value.as_object_mut(){object.insert("id".into(),json!(id));}items.push(value)}
 Ok(Json(json!({"notifications":items})))
}
pub(super) async fn unread_summary(State(s):State<AppState>,h:HeaderMap)->Result<Json<Value>,StatusCode>{let uid=current_user(&s,&h).await?;let count=s.notifications.count_documents(doc!{"user_id":&uid,"is_read":false},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;Ok(Json(json!({"notifications":count,"comments":0})))}
pub(super) async fn mark_read(State(s):State<AppState>,h:HeaderMap,Json(p):Json<MarkRead>)->Result<Json<Value>,StatusCode>{
 let uid=current_user(&s,&h).await?;let mut filter=doc!{"user_id":&uid,"is_read":false};
 if let Some(ids)=p.notification_ids{let parsed:Result<Vec<_>,_>=ids.iter().map(|id|mongodb::bson::oid::ObjectId::parse_str(id)).collect();filter.insert("_id",doc!{"$in":parsed.map_err(|_|StatusCode::BAD_REQUEST)?});}
 let result=s.notifications.update_many(filter,doc!{"$set":{"is_read":true,"read_at":DateTime::now()}},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 Ok(Json(json!({"success":true,"modified_count":result.modified_count})))
}
pub(super) async fn get_preferences(State(s):State<AppState>,h:HeaderMap)->Result<Json<Value>,StatusCode>{
 let uid=current_user(&s,&h).await?;let user=s.users.find_one(doc!{"_id":&uid},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::NOT_FOUND)?;
 Ok(Json(user.get_document("notification_preferences").map(|v|mongodb::bson::from_document(v.clone()).unwrap_or_else(|_|json!({}))).unwrap_or_else(|_|json!({"market_alerts":true,"security_alerts":true,"system_alerts":true}))))
}
pub(super) async fn update_preferences(State(s):State<AppState>,h:HeaderMap,Json(p):Json<Preferences>)->Result<Json<Value>,StatusCode>{
 let uid=current_user(&s,&h).await?;let document=mongodb::bson::to_document(&p).map_err(|_|StatusCode::BAD_REQUEST)?;
 s.users.update_one(doc!{"_id":&uid},doc!{"$set":{"notification_preferences":document,"updated_at":DateTime::now()}},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 Ok(Json(json!({"success":true})))
}
#[derive(Deserialize)]pub struct InternalNotification{user_id:String,notification_type:String,title:String,body:String,#[serde(default)]data:Value}
pub(super) async fn send_internal(State(s):State<AppState>,h:HeaderMap,Json(p):Json<InternalNotification>)->Result<Json<Value>,StatusCode>{
 let expected=env::var("QOIN_INTERNAL_API_KEY").map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 let supplied=h.get("x-qoin-internal-key").and_then(|v|v.to_str().ok()).ok_or(StatusCode::UNAUTHORIZED)?;
 if expected.len()<32||supplied!=expected{return Err(StatusCode::UNAUTHORIZED)}
 if p.user_id.is_empty()||p.title.trim().is_empty()||p.body.trim().is_empty(){return Err(StatusCode::BAD_REQUEST)}
 let user=ensure_user_record(&s.users,&p.user_id).await?;
 let _=user;
 let record=doc!{"user_id":&p.user_id,"notification_type":&p.notification_type,"title":&p.title,"body":&p.body,"data":mongodb::bson::to_bson(&p.data).map_err(|_|StatusCode::BAD_REQUEST)?,"is_read":false,"created_at":DateTime::now()};
 s.notifications.insert_one(record,None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 Ok(Json(json!({"success":true,"stored":true,"push_delivery":"disabled"})))
}
