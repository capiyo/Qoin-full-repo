//! Disposable MongoDB integration coverage for Live queue lease fencing.
//! Run with QOIN_TEST_MONGODB_URI pointing to an isolated MongoDB deployment.
use mongodb::{bson::{doc, oid::ObjectId, Document}, options::{ClientOptions, FindOneAndUpdateOptions, ReturnDocument}, Client};

async fn claim(queue: &mongodb::Collection<Document>, id: &str, owner: &str, worker: &str, now: i64)
    -> mongodb::error::Result<Option<Document>> {
    queue.find_one_and_update(
        doc! { "_id": id, "owner_uid": owner, "status": "queued", "lease_expires_at_ms": { "$lte": now } },
        doc! { "$set": { "status": "processing", "lease_owner": worker, "lease_expires_at_ms": now + 30_000_i64 },
               "$inc": { "lease_generation": 1_i64 } },
        Some(FindOneAndUpdateOptions::builder().return_document(ReturnDocument::After).build()),
    ).await
}

async fn fence(queue: &mongodb::Collection<Document>, id: &str, owner: &str, worker: &str, generation: i64, now: i64)
    -> mongodb::error::Result<bool> {
    Ok(queue.find_one_and_update(
        doc! { "_id": id, "owner_uid": owner, "status": "processing", "lease_owner": worker,
               "lease_generation": generation, "lease_expires_at_ms": { "$gt": now } },
        doc! { "$set": { "submission_boundary_at_ms": now } },
        Some(FindOneAndUpdateOptions::builder().return_document(ReturnDocument::After).build()),
    ).await?.is_some())
}

#[tokio::test]
async fn live_queue_mongo_concurrent_takeover_expiry_and_owner_fencing() {
    let Ok(uri) = std::env::var("QOIN_TEST_MONGODB_URI") else {
        eprintln!("skipping: QOIN_TEST_MONGODB_URI is not configured");
        return;
    };
    let options = ClientOptions::parse(&uri).await.expect("valid disposable MongoDB URI");
    let client = Client::with_options(options).expect("MongoDB client");
    let name = format!("qoin_live_queue_it_{}", ObjectId::new().to_hex());
    let db = client.database(&name);
    let queue = db.collection::<Document>("live_order_intent_queue");
    let now = chrono::Utc::now().timestamp_millis();
    queue.insert_one(doc! { "_id":"race", "owner_uid":"owner-a", "status":"queued",
        "lease_expires_at_ms":now-1, "lease_generation":0_i64 }, None).await.expect("fixture");

    let (a, b) = tokio::join!(
        claim(&queue, "race", "owner-a", "worker-a", now),
        claim(&queue, "race", "owner-a", "worker-b", now),
    );
    let a = a.expect("worker A query");
    let b = b.expect("worker B query");
    assert_ne!(a.is_some(), b.is_some(), "only one concurrent claimant wins");
    let winner = a.or(b).expect("winning claim");
    let worker = winner.get_str("lease_owner").expect("worker").to_owned();
    let generation = winner.get_i64("lease_generation").expect("generation");
    let stale_worker = if worker == "worker-a" { "worker-b" } else { "worker-a" };
    assert!(!fence(&queue, "race", "owner-a", stale_worker, generation, now+1).await.expect("stale fence"));
    assert!(!fence(&queue, "race", "owner-b", &worker, generation, now+1).await.expect("owner fence"));

    // Simulate lease expiry during preflight and a failed heartbeat.
    queue.update_one(doc! { "_id":"race", "lease_owner":&worker, "lease_generation":generation },
        doc! { "$set": { "lease_expires_at_ms":now+2_i64 } }, None).await.expect("expire lease");
    assert!(!fence(&queue, "race", "owner-a", &worker, generation, now+3).await.expect("expired fence"));
    queue.insert_one(doc! { "_id":"heartbeat-failed", "owner_uid":"owner-a", "status":"processing",
        "lease_owner":"dead-worker", "lease_generation":4_i64, "lease_expires_at_ms":now-1 }, None)
        .await.expect("heartbeat failure fixture");
    assert!(!fence(&queue, "heartbeat-failed", "owner-a", "dead-worker", 4, now)
        .await.expect("heartbeat fence"));

    queue.insert_one(doc! { "_id":"owner-b-only", "owner_uid":"owner-b", "status":"queued",
        "lease_expires_at_ms":now-1, "lease_generation":0_i64 }, None).await.expect("owner fixture");
    assert!(claim(&queue, "owner-b-only", "owner-a", "worker-a", now)
        .await.expect("owner-scoped claim").is_none());
    db.drop(None).await.expect("drop disposable test database");
}
