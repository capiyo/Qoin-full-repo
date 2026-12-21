use axum::{extract::{Query, State}, http::{HeaderMap, StatusCode}, Json};
use mongodb::{bson::{doc, DateTime, Document}, options::{IndexOptions, UpdateOptions}, Collection};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{env, time::Duration};
use crate::{AppState, qoin_auth};

const MIN_AMOUNT_KES: i64 = 10;
const MAX_AMOUNT_KES: i64 = 150_000;

#[derive(Deserialize)]
pub(crate) struct CallbackAuth { token: String }

fn callback_authorized(token: &str) -> bool {
    let expected = match env::var("QOIN_MPESA_CALLBACK_TOKEN") { Ok(value) if value.len() >= 32 => value, _ => return false };
    if token.len() != expected.len() { return false; }
    token.as_bytes().iter().zip(expected.as_bytes()).fold(0u8, |acc, (a,b)| acc | (a ^ b)) == 0
}

#[derive(Deserialize)]
pub(crate) struct PaymentRequest {
    amount_kes: i64,
    phone_number: String,
}

fn transaction_collection(s: &AppState) -> Collection<Document> {
    s.database.collection("qoin_payment_transactions")
}
fn wallet_collection(s: &AppState) -> Collection<Document> {
    s.database.collection("qoin_wallets")
}
async fn authenticated_user(headers: &HeaderMap, s: &AppState) -> Result<String, StatusCode> {
    let value = headers.get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok()).ok_or(StatusCode::UNAUTHORIZED)?;
    let token = value.strip_prefix("Bearer ").ok_or(StatusCode::UNAUTHORIZED)?;
    let (id, _) = qoin_auth::verify_session(&s.auth_secret, token)?;
    s.users.find_one(doc!{"_id":&id,"status":"active"},None).await
        .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(id)
}
fn normalize_phone(input: &str) -> Result<String, StatusCode> {
    let raw=input.trim();
    if raw.chars().any(|ch| !(ch.is_ascii_digit() || matches!(ch,'+' | ' ' | '-' | '(' | ')'))) { return Err(StatusCode::BAD_REQUEST); }
    let digits: String = raw.chars().filter(|ch| ch.is_ascii_digit() || *ch == '+').collect();
    let normalized = if let Some(rest) = digits.strip_prefix("+254") {
        format!("254{rest}")
    } else if let Some(rest) = digits.strip_prefix("254") {
        format!("254{rest}")
    } else if let Some(rest) = digits.strip_prefix('0') {
        format!("254{rest}")
    } else {
        return Err(StatusCode::BAD_REQUEST);
    };
    if normalized.len() != 12 || !normalized.starts_with("254")
        || !normalized[3..].bytes().all(|b| b.is_ascii_digit())
        || !matches!(normalized.as_bytes()[3], b'1' | b'7') {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(normalized)
}
fn json_i64(value: &Value) -> Option<i64> {
    value.as_i64()
        .or_else(||value.as_str().and_then(|raw|raw.parse::<i64>().ok()))
        .or_else(||value.as_f64().filter(|number|number.fract()==0.0).map(|number|number as i64))
}
fn callback_result_code(value: &Value) -> Option<i64> {
    json_i64(value).filter(|code| *code >= 0)
}
fn new_id() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}
fn new_originator_id() -> String {
    let mut bytes = [0u8; 9];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}
fn config(name: &str) -> Result<String, StatusCode> {
    env::var(name).ok().filter(|v| !v.trim().is_empty()).ok_or(StatusCode::SERVICE_UNAVAILABLE)
}
fn callback_url(name: &str) -> Result<String, StatusCode> {
    let value=config(name)?;
    let token=config("QOIN_MPESA_CALLBACK_TOKEN")?;
    if token.len()<32 || !value.starts_with("https://") || !value.contains(&format!("token={token}")) {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(value)
}
fn stk_transaction_type() -> Result<String, StatusCode> {
    let value=env::var("QOIN_MPESA_TRANSACTION_TYPE").unwrap_or_else(|_|"CustomerPayBillOnline".into());
    if matches!(value.as_str(),"CustomerPayBillOnline" | "CustomerBuyGoodsOnline") { Ok(value) }
    else { Err(StatusCode::SERVICE_UNAVAILABLE) }
}
fn base_url() -> Result<String, StatusCode> {
    let value=env::var("QOIN_MPESA_BASE_URL").unwrap_or_else(|_| "https://sandbox.safaricom.co.ke".into());
    let normalized=value.trim_end_matches('/');
    if !matches!(normalized,"https://sandbox.safaricom.co.ke" | "https://api.safaricom.co.ke") { return Err(StatusCode::SERVICE_UNAVAILABLE); }
    Ok(normalized.to_owned())
}
async fn access_token(s: &AppState) -> Result<String, StatusCode> {
    let key = config("QOIN_MPESA_CONSUMER_KEY")?;
    let secret = config("QOIN_MPESA_CONSUMER_SECRET")?;
    let response = s.http_client.get(format!("{}/oauth/v1/generate?grant_type=client_credentials", base_url()?))
        .basic_auth(key, Some(secret)).timeout(Duration::from_secs(20)).send().await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    if !response.status().is_success() { return Err(StatusCode::BAD_GATEWAY); }
    response.json::<Value>().await.ok().and_then(|v| v.get("access_token").and_then(Value::as_str).map(str::to_owned))
        .ok_or(StatusCode::BAD_GATEWAY)
}
fn timestamp() -> String {
    let nairobi=chrono::FixedOffset::east_opt(3*60*60).expect("UTC+3 is a valid fixed offset");
    chrono::Utc::now().with_timezone(&nairobi).format("%Y%m%d%H%M%S").to_string()
}
fn stk_password(shortcode: &str, passkey: &str, time: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    STANDARD.encode(format!("{shortcode}{passkey}{time}"))
}
async fn ensure_wallet(s: &AppState, uid: &str) -> Result<(), StatusCode> {
    wallet_collection(s).update_one(doc!{"_id":uid},
        doc!{"$setOnInsert":{"balance_kes":0_i64,"applied_transactions":Vec::<String>::new(),"reserved_transactions":Vec::<String>::new(),"refunded_transactions":Vec::<String>::new(),"reversed_transactions":Vec::<String>::new(),"created_at":DateTime::now()}},
        Some(UpdateOptions::builder().upsert(true).build())).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(())
}
async fn apply_deposit(s: &AppState, uid: &str, transaction_id: &str, amount: i64) -> Result<(), StatusCode> {
    ensure_wallet(s, uid).await?;
    let transaction = transaction_collection(s).find_one(
        doc!{"_id":transaction_id,"user_id":uid,"type":"deposit","status":"succeeded"}, None
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let verified_phone = transaction.get_str("phone_number")
        .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.to_owned();
    wallet_collection(s).update_one(
        doc!{"_id":uid,"applied_transactions":{"$ne":transaction_id}},
        doc!{"$inc":{"balance_kes":amount},"$addToSet":{"applied_transactions":transaction_id},"$set":{"updated_at":DateTime::now()}},
        None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    // A successful STK confirmation proves control of this M-Pesa number at
    // payment time. Bind withdrawals to that server-recorded number instead
    // of trusting a client-supplied payout destination. Keep wallet_applied
    // false until this profile write succeeds so the reconciliation worker
    // can safely retry it without crediting the wallet twice.
    let user_update = s.users.update_one(
        doc!{"_id":uid,"status":"active"},
        doc!{"$set":{"verified_mpesa_phone":verified_phone,"mpesa_phone_verified_at":DateTime::now()}},
        None
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    if user_update.matched_count == 0 { return Err(StatusCode::UNAUTHORIZED); }
    transaction_collection(s).update_one(doc!{"_id":transaction_id},doc!{"$set":{"wallet_applied":true}},None)
        .await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(())
}
async fn refund_withdrawal(s: &AppState, uid: &str, transaction_id: &str, amount: i64) -> Result<(), StatusCode> {
    wallet_collection(s).update_one(
        doc!{"_id":uid,"reserved_transactions":transaction_id,"refunded_transactions":{"$ne":transaction_id}},
        doc!{"$inc":{"balance_kes":amount},"$addToSet":{"refunded_transactions":transaction_id},
            "$pull":{"reserved_transactions":transaction_id},"$set":{"updated_at":DateTime::now()}},
        None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    transaction_collection(s).update_one(doc!{"_id":transaction_id},
        doc!{"$set":{"wallet_refunded":true,"wallet_released":true}},None)
        .await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(())
}

async fn reverse_withdrawal(s: &AppState, uid: &str, transaction_id: &str, amount: i64) -> Result<(), StatusCode> {
    ensure_wallet(s, uid).await?;
    let wallet = wallet_collection(s).find_one(doc!{"_id":uid},None).await
        .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let reserved = wallet.get_array("reserved_transactions").ok().is_some_and(|items|
        items.iter().any(|value| value.as_str() == Some(transaction_id)));
    if reserved {
        refund_withdrawal(s, uid, transaction_id, amount).await?;
    } else {
        wallet_collection(s).update_one(
            doc!{"_id":uid,"reversed_transactions":{"$ne":transaction_id}},
            doc!{"$inc":{"balance_kes":amount},"$addToSet":{"reversed_transactions":transaction_id},
                "$set":{"updated_at":DateTime::now()}},
            None,
        ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    }
    transaction_collection(s).update_one(
        doc!{"_id":transaction_id},
        doc!{"$set":{"status":"reversed","wallet_reversed":true,"wallet_released":true,"manual_reconciliation_required":false,"reversed_at":DateTime::now()}},
        None,
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(())
}

fn is_b2c_reversal_status(status: &str) -> bool {
    matches!(status.trim().to_ascii_lowercase().as_str(), "reversed" | "reversal")
}

async fn release_withdrawal_reservation(s: &AppState, uid: &str, transaction_id: &str) -> Result<(), StatusCode> {
    // Successful B2C means the wallet debit is final, so remove only the
    // reservation marker; never credit the balance back.
    wallet_collection(s).update_one(
        doc!{"_id":uid},
        doc!{"$pull":{"reserved_transactions":transaction_id},"$set":{"updated_at":DateTime::now()}},
        None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    transaction_collection(s).update_one(doc!{"_id":transaction_id},
        doc!{"$set":{"wallet_released":true}},None)
        .await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(())
}
fn withdrawal_phone_matches(user: &Document, phone: &str) -> bool {
    user.get_str("verified_mpesa_phone").ok() == Some(phone)
}

fn validate_amount(amount: i64) -> Result<(), StatusCode> {
    if !(MIN_AMOUNT_KES..=MAX_AMOUNT_KES).contains(&amount) { return Err(StatusCode::BAD_REQUEST); }
    Ok(())
}

pub(crate) fn spawn_reconciliation_worker(s: AppState) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            if let Err(status)=reconcile_pending_stk(&s).await {
                tracing::warn!(?status,"M-Pesa STK reconciliation cycle failed");
            }
            if let Err(status)=reconcile_pending_b2c(&s).await {
                tracing::warn!(?status,"M-Pesa B2C withdrawal reconciliation cycle failed");
            }
        }
    });
}

async fn reconcile_pending_stk(s: &AppState) -> Result<(), StatusCode> {
    use futures_util::TryStreamExt;
    // Recover wallet writes if the process stopped after changing transaction state.
    let mut completed=transaction_collection(s).find(
        doc!{"type":"deposit","status":"succeeded","wallet_applied":{"$ne":true}},
        Some(mongodb::options::FindOptions::builder().sort(doc!{"created_at":1}).limit(100).build())
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    while let Some(item)=completed.try_next().await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)? {
        let id=item.get_str("_id").unwrap_or_default();
        let uid=item.get_str("user_id").unwrap_or_default();
        let amount=item.get_i64("amount_kes").unwrap_or(0);
        apply_deposit(s,uid,id,amount).await?;
    }
    let mut succeeded_withdrawals=transaction_collection(s).find(
        doc!{"type":"withdrawal","status":"succeeded","wallet_released":{"$ne":true}},
        Some(mongodb::options::FindOptions::builder().sort(doc!{"created_at":1}).limit(100).build())
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    while let Some(item)=succeeded_withdrawals.try_next().await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)? {
        let id=item.get_str("_id").unwrap_or_default();
        let uid=item.get_str("user_id").unwrap_or_default();
        release_withdrawal_reservation(s,uid,id).await?;
    }
    let mut failed=transaction_collection(s).find(
        doc!{"type":"withdrawal","status":"failed","wallet_refunded":{"$ne":true}},
        Some(mongodb::options::FindOptions::builder().sort(doc!{"created_at":1}).limit(100).build())
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    while let Some(item)=failed.try_next().await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)? {
        let id=item.get_str("_id").unwrap_or_default();
        let uid=item.get_str("user_id").unwrap_or_default();
        let amount=item.get_i64("amount_kes").unwrap_or(0);
        refund_withdrawal(s,uid,id,amount).await?;
    }

    // A crash after wallet reservation but before the provider request
    // leaves the transaction in "reserving". The provider is never called
    // until the CAS to "initiating" succeeds, so an aged reserving record is
    // safe to fail and refund with an idempotent wallet marker.
    let stale_reservation_cutoff = DateTime::from_millis(
        chrono::Utc::now().timestamp_millis().saturating_sub(120_000),
    );
    let mut stale_reservations = transaction_collection(s).find(
        doc! {
            "type": "withdrawal",
            "status": "reserving",
            "created_at": { "$lte": stale_reservation_cutoff }
        },
        Some(mongodb::options::FindOptions::builder()
            .sort(doc!{"created_at":1}).limit(100).build())
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    while let Some(item) = stale_reservations.try_next().await
        .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)? {
        let id = item.get_str("_id").unwrap_or_default();
        let uid = item.get_str("user_id").unwrap_or_default();
        let amount = item.get_i64("amount_kes").unwrap_or(0);
        let failed = transaction_collection(s).update_one(
            doc!{"_id":id,"status":"reserving"},
            doc!{"$set":{
                "status":"failed",
                "failure_reason":"reservation interrupted before provider dispatch",
                "completed_at":DateTime::now()
            }},
            None,
        ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
        if failed.matched_count > 0 {
            refund_withdrawal(s,uid,id,amount).await?;
        }
    }

    let cutoff=DateTime::from_millis(chrono::Utc::now().timestamp_millis()-15_000);
    let pending_filter=doc!{"type":"deposit","status":"pending","checkout_request_id":{"$exists":true},"created_at":{"$lte":cutoff}};
    if transaction_collection(s).find_one(pending_filter.clone(),None).await
        .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.is_none() { return Ok(()); }
    let token=match access_token(s).await {Ok(value)=>value,Err(_)=>return Ok(())};
    let shortcode=match config("QOIN_MPESA_SHORTCODE") {Ok(value)=>value,Err(_)=>return Ok(())};
    let passkey=match config("QOIN_MPESA_PASSKEY") {Ok(value)=>value,Err(_)=>return Ok(())};
    let mut cursor=transaction_collection(s).find(
        pending_filter,
        Some(mongodb::options::FindOptions::builder().sort(doc!{"created_at":1}).limit(50).build())
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    while let Some(item)=cursor.try_next().await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)? {
        let checkout=item.get_str("checkout_request_id").unwrap_or_default();
        let id=item.get_str("_id").unwrap_or_default().to_owned();
        let uid=item.get_str("user_id").unwrap_or_default().to_owned();
        let amount=item.get_i64("amount_kes").unwrap_or(0);
        let time=timestamp();
        let password=stk_password(&shortcode,&passkey,&time);
        let payload=json!({"BusinessShortCode":shortcode,"Password":password,"Timestamp":time,"CheckoutRequestID":checkout});
        let response=match s.http_client.post(format!("{}/mpesa/stkpushquery/v1/query",base_url()?))
            .bearer_auth(&token).json(&payload).timeout(Duration::from_secs(20)).send().await {
                Ok(value)=>value,Err(_)=>continue
            };
        if !response.status().is_success(){continue;}
        let body=response.json::<Value>().await.unwrap_or(Value::Null);
        if json_i64(&body["ResponseCode"])!=Some(0){continue;}
        let code=match json_i64(&body["ResultCode"]){Some(value)=>value,None=>continue};
        let description=body["ResultDesc"].as_str().unwrap_or("");
        if code==0 {
            let updated=transaction_collection(s).update_one(doc!{"_id":&id,"status":"pending"},
                doc!{"$set":{"status":"succeeded","confirmation_source":"stk_query","result_description":description,"completed_at":DateTime::now()}},None).await
                .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
            if updated.matched_count>0 || transaction_collection(s).find_one(doc!{"_id":&id,"status":"succeeded"},None).await
                .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.is_some() {
                apply_deposit(s,&uid,&id,amount).await?;
            }
        } else if matches!(code,1|17|1032|1037|1019|2001) {
            let _=transaction_collection(s).update_one(doc!{"_id":&id,"status":"pending"},
                doc!{"$set":{"status":"failed","result_code":code,"result_description":description,"confirmation_source":"stk_query","completed_at":DateTime::now()}},None).await
                .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
        }
    }
    Ok(())
}

const MAX_B2C_STATUS_QUERY_ATTEMPTS: i64 = 30;

#[allow(clippy::too_many_arguments)]
fn b2c_status_query_payload(
    initiator: &str,
    credential: &str,
    shortcode: &str,
    result_url: &str,
    timeout_url: &str,
    receipt: &str,
    original_conversation: &str,
    occasion: &str,
) -> Value {
    json!({
        "Initiator":initiator,
        "SecurityCredential":credential,
        "CommandID":"TransactionStatusQuery",
        "TransactionID":receipt,
        "OriginalConversationID":original_conversation,
        "PartyA":shortcode,
        "IdentifierType":4,
        "QueueTimeOutURL":timeout_url,
        "ResultURL":result_url,
        "Remarks":"Qoin withdrawal status reconciliation",
        "Occasion":occasion
    })
}

async fn reconcile_pending_b2c(s: &AppState) -> Result<(), StatusCode> {
    use futures_util::TryStreamExt;
    let token = match access_token(s).await { Ok(value) => value, Err(_) => return Ok(()) };
    let initiator = match config("QOIN_MPESA_B2C_INITIATOR_NAME") { Ok(value) => value, Err(_) => return Ok(()) };
    let credential = match config("QOIN_MPESA_B2C_SECURITY_CREDENTIAL") { Ok(value) => value, Err(_) => return Ok(()) };
    let shortcode = match config("QOIN_MPESA_SHORTCODE") { Ok(value) => value, Err(_) => return Ok(()) };
    let result_url = match callback_url("QOIN_MPESA_B2C_RESULT_URL") { Ok(value) => value, Err(_) => return Ok(()) };
    let timeout_url = match callback_url("QOIN_MPESA_B2C_TIMEOUT_URL") { Ok(value) => value, Err(_) => return Ok(()) };
    let base = match base_url() { Ok(value) => value, Err(_) => return Ok(()) };
    transaction_collection(s).update_many(
        doc!{"type":"withdrawal","status":{"$in":["pending","processing","unknown"]},
            "status_query_attempts":{"$gte":MAX_B2C_STATUS_QUERY_ATTEMPTS}},
        doc!{"$set":{"manual_reconciliation_required":true,"status_query_exhausted_at":DateTime::now()}},
        None,
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    let cutoff = DateTime::from_millis(chrono::Utc::now().timestamp_millis().saturating_sub(60_000));
    let filter = doc!{
        "type":"withdrawal",
        "status":{"$in":["pending","processing","unknown"]},
        "status_query_attempts":{"$lt":MAX_B2C_STATUS_QUERY_ATTEMPTS},
        "$or":[
            {"status_query_last_requested_at":{"$exists":false}},
            {"status_query_last_requested_at":{"$lte":cutoff}}
        ]
    };
    let mut cursor = transaction_collection(s).find(
        filter,
        Some(mongodb::options::FindOptions::builder().sort(doc!{"created_at":1}).limit(25).build())
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    while let Some(item) = cursor.try_next().await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)? {
        let id = item.get_str("_id").unwrap_or_default().to_owned();
        let original_conversation = item.get_str("originator_conversation_id").unwrap_or_default().to_owned();
        if id.is_empty() || original_conversation.is_empty() { continue; }
        let receipt = item.get_str("receipt_number").unwrap_or_default().to_owned();
        let requested_at = DateTime::now();
        let claimed = transaction_collection(s).update_one(
            doc!{"_id":&id,"status":{"$in":["pending","processing","unknown"]},
                "status_query_attempts":{"$lt":MAX_B2C_STATUS_QUERY_ATTEMPTS},
                "$or":[
                    {"status_query_last_requested_at":{"$exists":false}},
                    {"status_query_last_requested_at":{"$lte":cutoff}}
                ]},
            doc!{"$set":{"status_query_last_requested_at":requested_at},"$inc":{"status_query_attempts":1}},
            None,
        ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
        if claimed.matched_count == 0 { continue; }

        // TransactionStatusQuery is read-only: it reconciles the original
        // conversation and never resubmits the customer's payout.
        let transaction_reference = if receipt.is_empty() {
            original_conversation.as_str()
        } else {
            receipt.as_str()
        };
        let payload = b2c_status_query_payload(
            &initiator, &credential, &shortcode, &result_url, &timeout_url,
            transaction_reference, &original_conversation, &id,
        );
        let response = match s.http_client.post(format!("{}/mpesa/transactionstatus/v1/query",base))
            .bearer_auth(&token).json(&payload).timeout(Duration::from_secs(20)).send().await {
                Ok(value) => value,
                Err(error) => {
                    let _=transaction_collection(s).update_one(doc!{"_id":&id},
                        doc!{"$set":{"status_query_error":error.to_string()}},None).await;
                    continue;
                }
            };
        let http_status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !http_status.is_success() || json_i64(&body["ResponseCode"]) != Some(0) {
            let _=transaction_collection(s).update_one(doc!{"_id":&id},
                doc!{"$set":{"status_query_error":body["ResponseDescription"].as_str().unwrap_or("M-Pesa status query was not accepted")}},None).await;
            continue;
        }
        let query_originator = body["OriginatorConversationID"].as_str().unwrap_or_default();
        if query_originator.is_empty() { continue; }
        let query_conversation = body["ConversationID"].as_str().unwrap_or_default();
        let _=transaction_collection(s).update_one(
            doc!{"_id":&id,"status":{"$in":["pending","processing","unknown"]}},
            doc!{"$set":{"status_query_originator_id":query_originator,"status_query_conversation_id":query_conversation,"status_query_accepted_at":DateTime::now()},
                 "$push":{"status_query_originator_ids":{"$each":[query_originator],"$slice":-30}}},
            None,
        ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    }
    Ok(())
}

pub(crate) async fn initialize(s: &AppState) -> Result<(), mongodb::error::Error> {
    let tx = transaction_collection(s);
    tx.create_index(mongodb::IndexModel::builder().keys(doc!{"user_id":1,"idempotency_key":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await?;
    tx.create_index(mongodb::IndexModel::builder().keys(doc!{"checkout_request_id":1})
        .options(IndexOptions::builder().unique(true).sparse(true).build()).build(),None).await?;
    tx.create_index(mongodb::IndexModel::builder().keys(doc!{"status_query_originator_id":1})
        .options(IndexOptions::builder().unique(true).sparse(true).build()).build(),None).await?;
    tx.create_index(mongodb::IndexModel::builder().keys(doc!{"status_query_originator_ids":1}).build(),None).await?;
    tx.update_many(doc!{"type":"withdrawal","status_query_attempts":{"$exists":false}},
        doc!{"$set":{"status_query_attempts":0}},None).await?;
    tx.update_many(doc!{"type":"withdrawal","status":{"$in":["pending","processing","unknown"]},
        "status_query_attempts":{"$gte":MAX_B2C_STATUS_QUERY_ATTEMPTS}},
        doc!{"$set":{"manual_reconciliation_required":true,"status_query_exhausted_at":DateTime::now()}},None).await?;
    tx.create_index(mongodb::IndexModel::builder().keys(doc!{"originator_conversation_id":1})
        .options(IndexOptions::builder().unique(true).sparse(true).build()).build(),None).await?;
    tx.create_index(mongodb::IndexModel::builder().keys(doc!{"user_id":1,"created_at":-1}).build(),None).await?;
    tx.create_index(mongodb::IndexModel::builder().keys(doc!{"type":1,"status":1,"created_at":1}).build(),None).await?;
    wallet_collection(s).create_index(mongodb::IndexModel::builder()
        .keys(doc!{"updated_at":-1}).build(),None).await?;
    Ok(())
}

/// Optional cleared-wallet threshold. The owner-account default is zero;
/// operators can raise it with QOIN_LIVE_MIN_WALLET_KES.
pub(crate) async fn live_wallet_eligibility(
    s: &AppState, uid: &str,
) -> Result<(bool, i64, Option<i64>), StatusCode> {
    ensure_wallet(s, uid).await?;
    let wallet = wallet_collection(s).find_one(doc!{"_id":uid},None).await
        .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let balance_kes = wallet.get_i64("balance_kes").unwrap_or(0);
    let minimum_kes = match env::var("QOIN_LIVE_MIN_WALLET_KES") {
        Ok(value) => {
            let parsed = value.trim().parse::<i64>().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            if parsed < 0 { return Err(StatusCode::SERVICE_UNAVAILABLE); }
            Some(parsed)
        }
        Err(env::VarError::NotPresent) => Some(0),
        Err(_) => return Err(StatusCode::SERVICE_UNAVAILABLE),
    };
    let eligible = minimum_kes.is_some_and(|minimum| balance_kes >= minimum);
    Ok((eligible, balance_kes, minimum_kes))
}

pub(crate) async fn balance(State(s): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
    let uid = authenticated_user(&headers, &s).await?;
    ensure_wallet(&s, &uid).await?;
    let wallet = wallet_collection(&s).find_one(doc!{"_id":&uid},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let available_kes = wallet.get_i64("balance_kes").unwrap_or(0);
    use futures_util::TryStreamExt;
    let reserved_ids = wallet.get_array("reserved_transactions").ok()
        .map(|items| items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect::<Vec<_>>())
        .unwrap_or_default();
    let mut reserved_kes = 0_i64;
    if !reserved_ids.is_empty() {
        let mut cursor = transaction_collection(&s).find(
            doc!{"_id":{"$in":&reserved_ids},"user_id":&uid,"type":"withdrawal"},
            Some(mongodb::options::FindOptions::builder().projection(doc!{"amount_kes":1}).build())
        ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
        while let Some(transaction) = cursor.try_next().await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)? {
            reserved_kes = reserved_kes.checked_add(transaction.get_i64("amount_kes").unwrap_or(0))
                .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        }
    }
    let total_kes = available_kes.checked_add(reserved_kes).ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(Json(json!({
        "currency":"KES",
        "balance_kes":available_kes,
        "available_kes":available_kes,
        "reserved_kes":reserved_kes,
        "total_kes":total_kes
    })))
}

pub(crate) async fn transactions(State(s): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
    let uid = authenticated_user(&headers, &s).await?;
    let options = mongodb::options::FindOptions::builder().sort(doc!{"created_at":-1}).limit(100).build();
    let mut cursor = transaction_collection(&s).find(doc!{"user_id":uid},Some(options)).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    let mut items = Vec::new();
    use futures_util::TryStreamExt;
    while let Some(item) = cursor.try_next().await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)? {
        let id = item.get_str("_id").unwrap_or_default();
        items.push(json!({
            "id":id,"type":item.get_str("type").unwrap_or(""),
            "amount_kes":item.get_i64("amount_kes").unwrap_or(0),
            "phone_number":item.get_str("phone_number").unwrap_or(""),
            "status":item.get_str("status").unwrap_or(""),
            "receipt_number":item.get_str("receipt_number").ok(),
            "status_query_error":item.get_str("status_query_error").ok(),
            "status_query_attempts":item.get_i64("status_query_attempts").unwrap_or(0),
            "manual_reconciliation_required":item.get_bool("manual_reconciliation_required").unwrap_or(false),
            "wallet_reversed":item.get_bool("wallet_reversed").unwrap_or(false),
            "created_at":item.get_datetime("created_at").ok().and_then(|v|chrono::DateTime::<chrono::Utc>::from_timestamp_millis(v.timestamp_millis())).map(|v|v.to_rfc3339())
        }));
    }
    Ok(Json(json!({"items":items,"currency":"KES"})))
}

pub(crate) async fn deposit(State(s): State<AppState>, headers: HeaderMap, Json(input): Json<PaymentRequest>) -> Result<Json<Value>, StatusCode> {
    let uid = authenticated_user(&headers, &s).await?;
    validate_amount(input.amount_kes)?;
    let phone = normalize_phone(&input.phone_number)?;
    let key = headers.get("idempotency-key").and_then(|v|v.to_str().ok())
        .filter(|v| !v.trim().is_empty() && v.len() <= 128).ok_or(StatusCode::BAD_REQUEST)?;
    let token = access_token(&s).await?;
    let shortcode = config("QOIN_MPESA_SHORTCODE")?;
    let passkey = config("QOIN_MPESA_PASSKEY")?;
    let callback = callback_url("QOIN_MPESA_STK_CALLBACK_URL")?;
    let transaction_type = stk_transaction_type()?;
    let tx = transaction_collection(&s);
    if let Some(existing) = tx.find_one(doc!{"user_id":&uid,"idempotency_key":key},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)? {
        if existing.get_str("type").ok()!=Some("deposit")
            || existing.get_i64("amount_kes").ok()!=Some(input.amount_kes)
            || existing.get_str("phone_number").ok()!=Some(phone.as_str()) {
            return Err(StatusCode::CONFLICT);
        }
        return Ok(Json(json!({"transaction_id":existing.get_str("_id").unwrap_or_default(),"status":existing.get_str("status").unwrap_or("pending"),"message":"This request was already received."})));
    }
    let id = new_id();
    tx.insert_one(doc!{"_id":&id,"user_id":&uid,"idempotency_key":key,"type":"deposit","amount_kes":input.amount_kes,
        "phone_number":&phone,"status":"initiating","created_at":DateTime::now(),"currency":"KES"},None).await
        .map_err(|e| if e.to_string().contains("E11000") {StatusCode::CONFLICT} else {StatusCode::SERVICE_UNAVAILABLE})?;
    let time = timestamp();
    let password = stk_password(&shortcode,&passkey,&time);
    let payload = json!({
        "BusinessShortCode":shortcode,"Password":password,"Timestamp":time,"TransactionType":transaction_type,
        "Amount":input.amount_kes,"PartyA":phone,"PartyB":shortcode,"PhoneNumber":phone,
        "CallBackURL":callback,"AccountReference":"QOIN","TransactionDesc":"Qoin wallet deposit"
    });
    let response = s.http_client.post(format!("{}/mpesa/stkpush/v1/processrequest",base_url()?))
        .bearer_auth(token).json(&payload).timeout(Duration::from_secs(30)).send().await;
    let response = match response {
        Ok(value) => value,
        Err(_) => {
            let _=tx.update_one(doc!{"_id":&id},doc!{"$set":{"status":"unknown","failure_reason":"Daraja request outcome unknown; do not retry without checking status"}},None).await;
            return Err(StatusCode::BAD_GATEWAY);
        }
    };
    let status = response.status();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    if status.is_server_error() || (status.is_success() && json_i64(&body["ResponseCode"]).is_none()) {
        let _=tx.update_one(doc!{"_id":&id},doc!{"$set":{"status":"unknown","failure_reason":"Daraja response was ambiguous; reconcile before retry"}},None).await;
        return Err(StatusCode::BAD_GATEWAY);
    }
    if !status.is_success() || json_i64(&body["ResponseCode"]) != Some(0) {
        let _=tx.update_one(doc!{"_id":&id},doc!{"$set":{"status":"failed","failure_reason":"Daraja rejected STK request"}},None).await;
        return Err(StatusCode::BAD_GATEWAY);
    }
    let checkout = match body.get("CheckoutRequestID").and_then(Value::as_str) {
        Some(value) => value,
        None => { let _=tx.update_one(doc!{"_id":&id},doc!{"$set":{"status":"unknown","failure_reason":"Daraja response omitted CheckoutRequestID"}},None).await; return Err(StatusCode::BAD_GATEWAY); }
    };
    tx.update_one(doc!{"_id":&id},doc!{"$set":{"status":"pending","checkout_request_id":checkout,
        "merchant_request_id":body.get("MerchantRequestID").and_then(Value::as_str).unwrap_or(""),
        "response_description":body.get("ResponseDescription").and_then(Value::as_str).unwrap_or("")}},None).await
        .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(Json(json!({"transaction_id":id,"status":"pending","message":"Check your phone and enter your M-Pesa PIN to complete the deposit."})))
}

pub(crate) async fn withdraw(State(s): State<AppState>, headers: HeaderMap, Json(input): Json<PaymentRequest>) -> Result<Json<Value>, StatusCode> {
    let uid = authenticated_user(&headers, &s).await?;
    validate_amount(input.amount_kes)?;
    let phone = normalize_phone(&input.phone_number)?;
    let user = s.users.find_one(doc!{"_id":&uid,"status":"active"},None).await
        .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::UNAUTHORIZED)?;
    if !withdrawal_phone_matches(&user, &phone) {
        return Err(StatusCode::FORBIDDEN);
    }
    let key = headers.get("idempotency-key").and_then(|v|v.to_str().ok())
        .filter(|v| !v.trim().is_empty() && v.len() <= 128).ok_or(StatusCode::BAD_REQUEST)?;
    let token = access_token(&s).await?;
    let initiator = config("QOIN_MPESA_B2C_INITIATOR_NAME")?;
    let credential = config("QOIN_MPESA_B2C_SECURITY_CREDENTIAL")?;
    let shortcode = config("QOIN_MPESA_SHORTCODE")?;
    let result_url = callback_url("QOIN_MPESA_B2C_RESULT_URL")?;
    let timeout_url = callback_url("QOIN_MPESA_B2C_TIMEOUT_URL")?;
    let tx = transaction_collection(&s);
    if let Some(existing) = tx.find_one(doc!{"user_id":&uid,"idempotency_key":key},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)? {
        if existing.get_str("type").ok()!=Some("withdrawal")
            || existing.get_i64("amount_kes").ok()!=Some(input.amount_kes)
            || existing.get_str("phone_number").ok()!=Some(phone.as_str()) {
            return Err(StatusCode::CONFLICT);
        }
        return Ok(Json(json!({"transaction_id":existing.get_str("_id").unwrap_or_default(),"status":existing.get_str("status").unwrap_or("pending"),"message":"This request was already received."})));
    }
    ensure_wallet(&s,&uid).await?;
    let id = new_id();
    let originator_id = new_originator_id();
    tx.insert_one(doc!{"_id":&id,"user_id":&uid,"idempotency_key":key,"type":"withdrawal","amount_kes":input.amount_kes,
        "phone_number":&phone,"originator_conversation_id":&originator_id,"status":"reserving","status_query_attempts":0,"created_at":DateTime::now(),"currency":"KES"},None).await
        .map_err(|e| if e.to_string().contains("E11000") {StatusCode::CONFLICT} else {StatusCode::SERVICE_UNAVAILABLE})?;
    let reserve = wallet_collection(&s).update_one(
        doc!{"_id":&uid,"balance_kes":{"$gte":input.amount_kes},"reserved_transactions":{"$ne":&id}},
        doc!{"$inc":{"balance_kes":-input.amount_kes},"$addToSet":{"reserved_transactions":&id},"$set":{"updated_at":DateTime::now()}},None).await
        .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    if reserve.matched_count == 0 {
        let _=tx.update_one(doc!{"_id":&id,"status":"reserving"},doc!{"$set":{"status":"rejected","failure_reason":"Insufficient wallet balance"}},None).await;
        return Err(StatusCode::CONFLICT);
    }
    // The provider call is permitted only after the wallet reservation and
    // the transaction's initiating state are both durably recorded.
    let initiating = tx.update_one(
        doc!{"_id":&id,"status":"reserving"},
        doc!{"$set":{"status":"initiating","wallet_reserved":true,"initiated_at":DateTime::now()}},
        None,
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    if initiating.matched_count == 0 {
        // A stale-reservation reconciler may have won the CAS before this
        // request reached the provider. Release any wallet debit; the
        // refunded_transactions set makes this safe to retry.
        refund_withdrawal(&s,&uid,&id,input.amount_kes).await?;
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let payload = json!({
        "OriginatorConversationID":originator_id,"InitiatorName":initiator,"SecurityCredential":credential,"CommandID":"BusinessPayment",
        "Amount":input.amount_kes,"PartyA":shortcode,"PartyB":phone,
        "Remarks":"Qoin wallet withdrawal","QueueTimeOutURL":timeout_url,"ResultURL":result_url,
        "Occassion":"Qoin withdrawal"
    });
    let response = s.http_client.post(format!("{}/mpesa/b2c/v3/paymentrequest",base_url()?))
        .bearer_auth(token).json(&payload).timeout(Duration::from_secs(30)).send().await;
    let response = match response {
        Ok(value)=>value,
        Err(_)=>{
            let _=tx.update_one(
                doc!{"_id":&id,"status":"initiating"},
                doc!{"$set":{"status":"processing","failure_reason":"Provider response not received; funds remain reserved pending reconciliation"}},
                None,
            ).await;
            let current=tx.find_one(doc!{"_id":&id},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
            let state=current.as_ref().and_then(|value|value.get_str("status").ok()).unwrap_or("processing");
            return Ok(Json(json!({"transaction_id":id,"status":state,"message":"Withdrawal outcome is being reconciled. Do not submit it again."})));
        }
    };
    let status = response.status();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    if status.is_server_error() || (status.is_success() && json_i64(&body["ResponseCode"]).is_none()) {
        let _=tx.update_one(
            doc!{"_id":&id,"status":"initiating"},
            doc!{"$set":{"status":"processing","failure_reason":"Daraja response was ambiguous; funds remain reserved for reconciliation"}},
            None,
        ).await;
        let current=tx.find_one(doc!{"_id":&id},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
        let state=current.as_ref().and_then(|value|value.get_str("status").ok()).unwrap_or("processing");
        return Ok(Json(json!({"transaction_id":id,"status":state,"message":"Withdrawal outcome is being reconciled. Do not submit it again."})));
    }
    if !status.is_success() || json_i64(&body["ResponseCode"]) != Some(0) {
        let failed = tx.update_one(
            doc!{"_id":&id,"status":"initiating"},
            doc!{"$set":{"status":"failed","failure_reason":"Daraja rejected B2C request"}},
            None,
        ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
        if failed.matched_count > 0 {
            refund_withdrawal(&s,&uid,&id,input.amount_kes).await?;
            return Err(StatusCode::BAD_GATEWAY);
        }
        let current=tx.find_one(doc!{"_id":&id},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
        let state=current.as_ref().and_then(|value|value.get_str("status").ok()).unwrap_or("processing");
        return Ok(Json(json!({"transaction_id":id,"status":state,"message":"Provider callback already advanced this withdrawal; reconciliation is authoritative."})));
    }
    let conversation = body.get("ConversationID").and_then(Value::as_str).unwrap_or_default();
    let returned_originator = body.get("OriginatorConversationID").and_then(Value::as_str).unwrap_or_default();
    if returned_originator != originator_id || conversation.is_empty() {
        let _=tx.update_one(
            doc!{"_id":&id,"status":"initiating"},
            doc!{"$set":{"status":"processing","conversation_id":conversation,"failure_reason":"Daraja response did not echo the expected originator reference; reconcile before retry"}},
            None,
        ).await;
        let current=tx.find_one(doc!{"_id":&id},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
        let state=current.as_ref().and_then(|value|value.get_str("status").ok()).unwrap_or("processing");
        return Ok(Json(json!({"transaction_id":id,"status":state,"message":"Withdrawal acknowledgement received; provider reference requires reconciliation."})));
    }
    // A provider callback may arrive before the synchronous request
    // acknowledgement is persisted. Never overwrite a callback's terminal
    // status with this later "pending" acknowledgement.
    let acknowledged = tx.update_one(
        doc!{"_id":&id,"status":"initiating"},
        doc!{"$set":{"status":"pending",
            "conversation_id":conversation,"response_description":body.get("ResponseDescription").and_then(Value::as_str).unwrap_or("")}},
        None,
    ).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    if acknowledged.matched_count == 0 {
        let current = tx.find_one(doc!{"_id":&id},None).await
            .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
        let state=current.as_ref().and_then(|value|value.get_str("status").ok())
            .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        if !matches!(state, "succeeded" | "failed" | "processing" | "pending" | "unknown") {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        return Ok(Json(json!({"transaction_id":id,"status":state,"message":"Withdrawal state was advanced by the provider callback."})));
    }
    Ok(Json(json!({"transaction_id":id,"status":"pending","message":"Withdrawal is being processed by M-Pesa."})))
}

pub(crate) async fn stk_callback(State(s): State<AppState>, Query(auth): Query<CallbackAuth>, Json(body): Json<Value>) -> StatusCode {
    if !callback_authorized(&auth.token) { return StatusCode::UNAUTHORIZED; }
    let callback = &body["Body"]["stkCallback"];
    let checkout = match callback["CheckoutRequestID"].as_str() {Some(v)=>v,None=>return StatusCode::BAD_REQUEST};
    let result_code = match callback_result_code(&callback["ResultCode"]) {
        Some(code) => code,
        None => return StatusCode::BAD_REQUEST,
    };
    let tx = transaction_collection(&s);
    let existing = match tx.find_one(doc!{"checkout_request_id":checkout,"type":"deposit"},None).await {
        Ok(Some(value))=>value, _=>return StatusCode::OK
    };
    let id=existing.get_str("_id").unwrap_or_default().to_owned();
    let uid=existing.get_str("user_id").unwrap_or_default().to_owned();
    let amount=existing.get_i64("amount_kes").unwrap_or(0);
    let current_status=existing.get_str("status").unwrap_or_default();
    if result_code==0 {
        if current_status=="failed" || current_status=="rejected" { return StatusCode::OK; }
        let items=callback["CallbackMetadata"]["Item"].as_array().cloned().unwrap_or_default();
        let mut receipt=String::new();
        let mut confirmed_amount=None;
        let mut confirmed_phone=None;
        for item in items {
            match item["Name"].as_str().unwrap_or_default() {
                "MpesaReceiptNumber" => receipt=item["Value"].as_str().map(str::to_owned).unwrap_or_else(||item["Value"].to_string()),
                // Accept only exact integral KES values; never truncate a fractional callback amount.
                "Amount" => confirmed_amount=json_i64(&item["Value"]),
                "PhoneNumber" => confirmed_phone=item["Value"].as_i64().map(|v|v.to_string()).or_else(||item["Value"].as_str().map(str::to_owned)),
                _ => {}
            }
        }
        if confirmed_amount != Some(amount) || confirmed_phone.as_deref()!=existing.get_str("phone_number").ok() || receipt.is_empty() {
            tracing::error!(transaction_id=%id,"Safaricom STK callback metadata did not match the recorded payment");
            return StatusCode::BAD_REQUEST;
        }
        if current_status=="succeeded" {
            if apply_deposit(&s,&uid,&id,amount).await.is_err(){return StatusCode::INTERNAL_SERVER_ERROR;}
            return StatusCode::OK;
        }
        let updated=match tx.update_one(doc!{"_id":&id,"status":{"$in":["pending","initiating"]}},
            doc!{"$set":{"status":"succeeded","receipt_number":receipt,"manual_reconciliation_required":false,"completed_at":DateTime::now()}},None).await {
                Ok(result)=>result,Err(_)=>return StatusCode::INTERNAL_SERVER_ERROR
            };
        if updated.matched_count>0 && apply_deposit(&s,&uid,&id,amount).await.is_err(){return StatusCode::INTERNAL_SERVER_ERROR;}
    } else if current_status=="pending" || current_status=="initiating" {
        if tx.update_one(doc!{"_id":&id,"status":{"$in":["pending","initiating"]}},
            doc!{"$set":{"status":"failed","result_code":result_code,"result_description":callback["ResultDesc"].as_str().unwrap_or(""),"manual_reconciliation_required":false,"completed_at":DateTime::now()}},None).await.is_err() {
                return StatusCode::INTERNAL_SERVER_ERROR;
            }
    }
    StatusCode::OK
}

fn mpesa_result_parameter<'a>(result: &'a Value, key: &str) -> Option<&'a Value> {
    result["ResultParameters"]["ResultParameter"].as_array()?.iter()
        .find(|item| item["Key"].as_str() == Some(key))
        .map(|item| &item["Value"])
}

async fn apply_b2c_status_query_result(s: &AppState, existing: Document, result: &Value) -> StatusCode {
    let id = existing.get_str("_id").unwrap_or_default().to_owned();
    let uid = existing.get_str("user_id").unwrap_or_default().to_owned();
    let amount = existing.get_i64("amount_kes").unwrap_or(0);
    let phone = existing.get_str("phone_number").unwrap_or_default().to_owned();
    let query_code = match callback_result_code(&result["ResultCode"]) {
        Some(code) => code,
        None => return StatusCode::BAD_REQUEST,
    };
    let tx = transaction_collection(s);
    if query_code != 0 {
        if tx.update_one(
            doc!{"_id":&id,"status":{"$in":["pending","processing","unknown"]}},
            doc!{"$set":{"status":"unknown","status_query_error":result["ResultDesc"].as_str().unwrap_or("M-Pesa status query failed"),"status_query_checked_at":DateTime::now(),"status_query_last_requested_at":DateTime::now()}},
            None,
        ).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR;
        }
        return StatusCode::OK;
    }

    let transaction_status = mpesa_result_parameter(result, "TransactionStatus")
        .and_then(Value::as_str).unwrap_or_default().trim().to_ascii_lowercase();
    let current_status = existing.get_str("status").unwrap_or_default();
    if is_b2c_reversal_status(&transaction_status) {
        if matches!(current_status, "succeeded" | "pending" | "processing" | "unknown") {
            if reverse_withdrawal(s, &uid, &id, amount).await.is_err() {
                return StatusCode::INTERNAL_SERVER_ERROR;
            }
        } else {
            tracing::error!(transaction_id=%id, current_status=%current_status,
                "M-Pesa reported a withdrawal reversal after the wallet was already refunded or rejected; manual reconciliation required");
            let _ = tx.update_one(doc!{"_id":&id},
                doc!{"$set":{"status_query_conflict":"reversed","status_query_conflict_at":DateTime::now()}},None).await;
        }
        return StatusCode::OK;
    }
    if matches!(current_status, "succeeded" | "failed" | "rejected") {
        let agrees = (current_status == "succeeded"
            && matches!(transaction_status.as_str(), "completed" | "successful" | "success"))
            || (current_status == "failed"
                && matches!(transaction_status.as_str(), "failed" | "cancelled" | "canceled" | "rejected"));
        if agrees && current_status == "succeeded" {
            if release_withdrawal_reservation(s, &uid, &id).await.is_err() {
                return StatusCode::INTERNAL_SERVER_ERROR;
            }
        } else if agrees && current_status == "failed" {
            if refund_withdrawal(s, &uid, &id, amount).await.is_err() {
                return StatusCode::INTERNAL_SERVER_ERROR;
            }
        } else {
            tracing::error!(transaction_id=%id, current_status=%current_status, provider_status=%transaction_status,
                "Late M-Pesa status query conflicts with an already settled withdrawal; funds were not moved again");
            if tx.update_one(doc!{"_id":&id},
                doc!{"$set":{"status_query_conflict":transaction_status,"status_query_conflict_at":DateTime::now()}},None).await.is_err() {
                return StatusCode::INTERNAL_SERVER_ERROR;
            }
        }
        return StatusCode::OK;
    }
    if matches!(transaction_status.as_str(), "completed" | "successful" | "success") {
        // A status-query OriginatorConversationID/TransactionID is not a payout
        // receipt. Require the provider's explicit receipt parameter before success.
        let receipt = mpesa_result_parameter(result, "ReceiptNo")
            .or_else(|| mpesa_result_parameter(result, "TransactionReceipt"))
            .and_then(Value::as_str).unwrap_or_default();
        let confirmed_amount = mpesa_result_parameter(result, "Amount")
            .or_else(|| mpesa_result_parameter(result, "TransactionAmount"))
            .and_then(json_i64);
        let receiver = mpesa_result_parameter(result, "CreditPartyName")
            .or_else(|| mpesa_result_parameter(result, "ReceiverPartyPublicName"))
            .and_then(Value::as_str).unwrap_or_default();
        if receipt.is_empty() || confirmed_amount != Some(amount) || !receiver.starts_with(&phone) {
            if tx.update_one(
                doc!{"_id":&id,"status":{"$in":["pending","processing","unknown"]}},
                doc!{"$set":{"status":"unknown","status_query_error":"completed status did not match the reserved withdrawal amount/recipient/receipt","status_query_checked_at":DateTime::now(),"status_query_last_requested_at":DateTime::now()}},
                None,
            ).await.is_err() {
                return StatusCode::INTERNAL_SERVER_ERROR;
            }
            tracing::error!(transaction_id=%id,"M-Pesa status query did not match the recorded withdrawal");
            return StatusCode::OK;
        }
        match tx.update_one(
            doc!{"_id":&id,"status":{"$in":["pending","processing","unknown"]}},
            doc!{"$set":{"status":"succeeded","receipt_number":receipt,"mpesa_transaction_id":result["TransactionID"].as_str().unwrap_or(receipt),"status_query_transaction_status":transaction_status,"manual_reconciliation_required":false,"completed_at":DateTime::now()}},
            None,
        ).await {
            Ok(updated) if updated.matched_count > 0 => {},
            Ok(_) => return StatusCode::INTERNAL_SERVER_ERROR,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR,
        }
        if release_withdrawal_reservation(s, &uid, &id).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR;
        }
        return StatusCode::OK;
    }

    if matches!(transaction_status.as_str(), "failed" | "cancelled" | "canceled" | "rejected") {
        match tx.update_one(
            doc!{"_id":&id,"status":{"$in":["pending","processing","unknown"]}},
            doc!{"$set":{"status":"failed","status_query_transaction_status":transaction_status,"failure_reason":mpesa_result_parameter(result,"TransactionReason").and_then(Value::as_str).unwrap_or("M-Pesa confirmed withdrawal failure"),"manual_reconciliation_required":false,"completed_at":DateTime::now()}},
            None,
        ).await {
            Ok(updated) if updated.matched_count > 0 => {},
            Ok(_) => return StatusCode::OK,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR,
        }
        if refund_withdrawal(s, &uid, &id, amount).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR;
        }
        return StatusCode::OK;
    }

    let next_status = if matches!(transaction_status.as_str(), "pending" | "processing" | "queued" | "in progress") {
        "processing"
    } else {
        "unknown"
    };
    match tx.update_one(
        doc!{"_id":&id,"status":{"$in":["pending","processing","unknown"]}},
        doc!{"$set":{"status":next_status,"status_query_transaction_status":transaction_status,"status_query_checked_at":DateTime::now(),"status_query_last_requested_at":DateTime::now()}},
        None,
    ).await {
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub(crate) async fn b2c_result(State(s): State<AppState>, Query(auth): Query<CallbackAuth>, Json(body): Json<Value>) -> StatusCode {
    if !callback_authorized(&auth.token) { return StatusCode::UNAUTHORIZED; }
    let result=&body["Result"];
    let conversation=result["ConversationID"].as_str().unwrap_or_default();
    let originator=result["OriginatorConversationID"].as_str().unwrap_or_default();
    if originator.is_empty() { return StatusCode::BAD_REQUEST; }
    let tx=transaction_collection(&s);
    if let Some(status_query) = match tx.find_one(doc!{"$or":[
        {"status_query_originator_id":originator},
        {"status_query_originator_ids":originator}
    ],"type":"withdrawal"},None).await {
        Ok(value) => value,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR,
    } {
        return apply_b2c_status_query_result(&s, status_query, result).await;
    }
    let existing=match tx.find_one(doc!{"originator_conversation_id":originator,"type":"withdrawal"},None).await {
        Ok(Some(value))=>value,_=>return StatusCode::INTERNAL_SERVER_ERROR
    };
    let id=existing.get_str("_id").unwrap_or_default().to_owned();
    let uid=existing.get_str("user_id").unwrap_or_default().to_owned();
    let amount=existing.get_i64("amount_kes").unwrap_or(0);
    let phone=existing.get_str("phone_number").unwrap_or_default().to_owned();
    let current_status=existing.get_str("status").unwrap_or_default();
    let code=match callback_result_code(&result["ResultCode"]) {
        Some(code) => code,
        None => return StatusCode::BAD_REQUEST,
    };
    if code==0 {
        if current_status=="failed" || current_status=="rejected" { return StatusCode::OK; }
        let mut receipt=result["TransactionID"].as_str().unwrap_or_default().to_owned();
        let mut confirmed_amount=None;
        let mut receiver=String::new();
        if let Some(items)=result["ResultParameters"]["ResultParameter"].as_array(){
            for item in items {
                match item["Key"].as_str().unwrap_or_default() {
                    "TransactionReceipt" => receipt=item["Value"].as_str().map(str::to_owned).unwrap_or_else(||item["Value"].to_string()),
                    "TransactionAmount" => confirmed_amount=json_i64(&item["Value"]),
                    "ReceiverPartyPublicName" => receiver=item["Value"].as_str().unwrap_or_default().to_owned(),
                    _ => {}
                }
            }
        }
        if receipt.is_empty() || confirmed_amount!=Some(amount) || !receiver.starts_with(&phone) {
            tracing::error!(transaction_id=%id,"Safaricom B2C callback did not match the recorded payout");
            return StatusCode::BAD_REQUEST;
        }
        if current_status=="succeeded" {
            if release_withdrawal_reservation(&s,&uid,&id).await.is_err(){return StatusCode::INTERNAL_SERVER_ERROR;}
            return StatusCode::OK;
        }
        match tx.update_one(doc!{"_id":&id,"status":{"$in":["initiating","pending","processing","unknown"]}},
            doc!{"$set":{"status":"succeeded","receipt_number":receipt,"mpesa_transaction_id":result["TransactionID"].as_str().unwrap_or(""),"conversation_id":conversation,"completed_at":DateTime::now()}},None).await {
                Ok(updated) if updated.matched_count>0 => {},
                Ok(_) => return StatusCode::INTERNAL_SERVER_ERROR,
                Err(_) => return StatusCode::INTERNAL_SERVER_ERROR
            }
        if release_withdrawal_reservation(&s,&uid,&id).await.is_err(){return StatusCode::INTERNAL_SERVER_ERROR;}
    } else {
        if current_status=="succeeded" { return StatusCode::OK; }
        if current_status!="failed" {
            match tx.update_one(doc!{"_id":&id,"status":{"$in":["initiating","pending","processing","unknown"]}},
                doc!{"$set":{"status":"failed","result_code":code,"result_description":result["ResultDesc"].as_str().unwrap_or(""),"completed_at":DateTime::now()}},None).await {
                    Ok(updated) if updated.matched_count>0 => {},
                    Ok(_) => return StatusCode::INTERNAL_SERVER_ERROR,
                    Err(_) => return StatusCode::INTERNAL_SERVER_ERROR
                }
        }
        if refund_withdrawal(&s,&uid,&id,amount).await.is_err(){return StatusCode::INTERNAL_SERVER_ERROR;}
    }
    StatusCode::OK
}

fn b2c_timeout_filter(originator: &str) -> Document {
    doc!{
        "$or":[
            {"originator_conversation_id":originator},
            {"status_query_originator_id":originator},
            {"status_query_originator_ids":originator}
        ],
        "type":"withdrawal",
        "status":{"$in":["initiating","pending","processing","unknown"]}
    }
}

pub(crate) async fn b2c_timeout(State(s): State<AppState>, Query(auth): Query<CallbackAuth>, Json(body): Json<Value>) -> StatusCode {
    if !callback_authorized(&auth.token) { return StatusCode::UNAUTHORIZED; }
    let originator=body["Result"]["OriginatorConversationID"].as_str().unwrap_or_default();
    if originator.is_empty() || originator.len() > 64 {
        return StatusCode::BAD_REQUEST;
    }
    // Daraja can deliver the timeout callback before the synchronous B2C
    // acknowledgement is persisted. Include "initiating" so that race does
    // not leave a later acknowledgement in "pending" with funds reserved.
    match transaction_collection(&s).update_one(
        b2c_timeout_filter(originator),
        doc!{"$set":{"status":"unknown","timeout_received_at":DateTime::now()}},
        None,
    ).await {
        Ok(_) => StatusCode::OK,
        Err(error) => {
            tracing::error!(error=%error, "M-Pesa B2C timeout callback could not be persisted");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_supported_kenyan_mobile_numbers() {
        assert_eq!(normalize_phone("0712345678").unwrap(), "254712345678");
        assert_eq!(normalize_phone("+254 112 345 678").unwrap(), "254112345678");
        assert_eq!(normalize_phone("254712345678").unwrap(), "254712345678");
    }

    #[test]
    fn rejects_invalid_or_non_mobile_numbers() {
        assert_eq!(normalize_phone("1234567890"), Err(StatusCode::BAD_REQUEST));
        assert_eq!(normalize_phone("abc0712345678"), Err(StatusCode::BAD_REQUEST));
        assert_eq!(normalize_phone("0812345678"), Err(StatusCode::BAD_REQUEST));
        assert_eq!(normalize_phone("254812345678"), Err(StatusCode::BAD_REQUEST));
        assert_eq!(normalize_phone("+25471234"), Err(StatusCode::BAD_REQUEST));
    }

    #[test]
    fn withdrawals_only_match_the_stk_verified_phone() {
        let user = doc!{"verified_mpesa_phone":"254712345678"};
        assert!(withdrawal_phone_matches(&user, "254712345678"));
        assert!(!withdrawal_phone_matches(&user, "254711111111"));
        assert!(!withdrawal_phone_matches(&doc!{}, "254712345678"));
    }

    #[test]
    fn originator_reference_fits_daraja_limit() {
        assert_eq!(new_originator_id().len(), 18);
    }

    #[test]
    fn callback_result_codes_must_be_present_and_non_negative() {
        assert_eq!(callback_result_code(&serde_json::json!(0)), Some(0));
        assert_eq!(callback_result_code(&serde_json::json!("1032")), Some(1032));
        assert_eq!(callback_result_code(&serde_json::json!(-1)), None);
        assert_eq!(callback_result_code(&serde_json::Value::Null), None);
        assert_eq!(callback_result_code(&serde_json::json!("invalid")), None);
    }

    #[test]
    fn parses_daraja_amounts_without_truncating_fractional_kes() {
        assert_eq!(json_i64(&serde_json::json!(150)), Some(150));
        assert_eq!(json_i64(&serde_json::json!("150")), Some(150));
        assert_eq!(json_i64(&serde_json::json!(150.0)), Some(150));
        assert_eq!(json_i64(&serde_json::json!(150.75)), None);
        assert_eq!(json_i64(&serde_json::json!(-0.5)), None);
    }

    #[test]
    fn parses_daraja_numeric_codes_from_string_or_number() {
        assert_eq!(json_i64(&serde_json::json!(0)), Some(0));
        assert_eq!(json_i64(&serde_json::json!("1032")), Some(1032));
        assert_eq!(json_i64(&serde_json::json!("pending")), None);
    }

    #[test]
    fn b2c_timeout_filter_recovers_original_and_status_query_timeouts() {
        let filter = b2c_timeout_filter("originator-123");
        assert_eq!(filter.get_str("type").ok(), Some("withdrawal"));
        let correlations = filter.get_array("$or").expect("callback correlation alternatives");
        assert!(correlations.iter().any(|value| value.as_document()
            .and_then(|doc| doc.get_str("originator_conversation_id").ok()) == Some("originator-123")));
        assert!(correlations.iter().any(|value| value.as_document()
            .and_then(|doc| doc.get_str("status_query_originator_ids").ok()) == Some("originator-123")));
        let statuses = filter.get_document("status").expect("status transition filter")
            .get_array("$in").expect("allowed statuses");
        for expected in ["initiating", "pending", "processing", "unknown"] {
            assert!(statuses.iter().any(|value| value.as_str() == Some(expected)));
        }
    }

    #[test]
    fn bounds_automatic_b2c_status_query_retries() {
        assert_eq!(MAX_B2C_STATUS_QUERY_ATTEMPTS, 30);
    }

    #[test]
    fn builds_read_only_b2c_status_query_using_original_reference() {
        let payload = b2c_status_query_payload(
            "initiator", "encrypted-credential", "600000",
            "https://example.test/result?token=secret",
            "https://example.test/timeout?token=secret",
            "original-b2c-reference", "original-b2c-reference", "withdrawal-123",
        );
        assert_eq!(payload["CommandID"], "TransactionStatusQuery");
        assert_eq!(payload["TransactionID"], "original-b2c-reference");
        assert_eq!(payload["OriginalConversationID"], "original-b2c-reference");
        assert_eq!(payload["IdentifierType"], 4);
        assert_eq!(payload["Occasion"], "withdrawal-123");
        assert_eq!(payload["ResultURL"], "https://example.test/result?token=secret");
        assert_eq!(payload["QueueTimeOutURL"], "https://example.test/timeout?token=secret");
    }

    #[test]
    fn recognizes_provider_confirmed_b2c_reversals() {
        assert!(is_b2c_reversal_status("Reversed"));
        assert!(is_b2c_reversal_status(" reversal "));
        assert!(!is_b2c_reversal_status("Completed"));
        assert!(!is_b2c_reversal_status("Pending"));
    }

    #[test]
    fn reads_transaction_status_query_result_parameters() {
        let result = serde_json::json!({"ResultParameters":{"ResultParameter":[
            {"Key":"TransactionStatus","Value":"Completed"},
            {"Key":"ReceiptNo","Value":"ABC123"},
            {"Key":"Amount","Value":150}
        ]}});
        assert_eq!(mpesa_result_parameter(&result,"TransactionStatus").and_then(Value::as_str),Some("Completed"));
        assert_eq!(mpesa_result_parameter(&result,"ReceiptNo").and_then(Value::as_str),Some("ABC123"));
        assert_eq!(mpesa_result_parameter(&result,"Amount").and_then(json_i64),Some(150));
        assert!(mpesa_result_parameter(&result,"Missing").is_none());
    }

    #[test]
    fn enforces_kes_amount_bounds() {
        assert!(validate_amount(10).is_ok());
        assert!(validate_amount(150_000).is_ok());
        assert_eq!(validate_amount(9), Err(StatusCode::BAD_REQUEST));
        assert_eq!(validate_amount(150_001), Err(StatusCode::BAD_REQUEST));
    }
}
