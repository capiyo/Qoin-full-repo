use crate::*;
use futures_util::TryStreamExt;
use std::collections::HashSet;

const LIVE_LEASE_MS: i64 = 30_000;
const LIVE_POLL_MS: u64 = 5_000;

fn broker_gate_passes(selected_accounts: usize, healthy_accounts: usize) -> bool {
    selected_accounts > 0 && selected_accounts == healthy_accounts
}

fn live_control_filter(owner_uid: &str, generation: i64, worker_id: &str, now_ms: i64) -> Document {
    doc! {
        "owner_uid": owner_uid,
        "generation": generation,
        "lease_generation": generation,
        "lease_owner": worker_id,
        "desired_state": "running",
        "execution_enabled": true,
        "execution_mode": "live",
        "lease_expires_at_ms": { "$gt": now_ms }
    }
}

fn live_claim_filter(owner_uid: &str, generation: i64, worker_id: &str, now_ms: i64) -> Document {
    doc! {
        "owner_uid": owner_uid,
        "generation": generation,
        "desired_state": "running",
        "execution_enabled": true,
        "execution_mode": "live",
        "$or": [
            { "lease_expires_at_ms": { "$lte": now_ms } },
            { "lease_expires_at_ms": { "$exists": false } },
            { "lease_owner": worker_id }
        ]
    }
}

async fn stop_live_for_broker_disconnect(
    controls: &Collection<Document>,
    owner_uid: &str,
    generation: i64,
    now_ms: i64,
) -> Result<(), mongodb::error::Error> {
    controls.update_one(
        doc! {
            "owner_uid": owner_uid,
            "generation": generation,
            "desired_state": "running",
            "execution_enabled": true,
            "execution_mode": "live"
        },
        doc! { "$set": {
            "desired_state": "stopped",
            "status": "error",
            "last_error": "broker_disconnected",
            "live_trading_enabled": false,
            "execution_enabled": false,
            "execution_mode": "disabled",
            "lease_owner": mongodb::bson::Bson::Null,
            "lease_expires_at_ms": 0_i64,
            "active_opportunities": 0_i64,
            "updated_at_ms": now_ms
        }},
        None,
    ).await.map(|_| ())
}

/// The only task authorized to invoke the broker order dispatcher. Its owner task
/// is created only from an explicitly armed, healthy Live control document.
pub(crate) fn spawn_live_execution_worker(state: AppState) {
    let supervisor = state.task_supervisor.clone();
    let _started = supervisor.spawn("live-execution-supervisor", move |mut cancellation| async move {
        let controls: Collection<Document> = state.database.collection("live_controls");
        let host = env::var("HOSTNAME").unwrap_or_else(|_| "qoin-instance".to_owned());
        let process = std::process::id();
        let mut nonce = 0_u64;
        loop {
            if *cancellation.borrow() { break; }
            let cursor = controls.find(
                doc! {
                    "desired_state": "running",
                    "execution_enabled": true,
                    "execution_mode": "live"
                },
                Some(FindOptions::builder().limit(200).build()),
            ).await;
            match cursor {
                Ok(cursor) => match cursor.try_collect::<Vec<Document>>().await {
                    Ok(sessions) => {
                        for session in sessions {
                            if *cancellation.borrow() { break; }
                            let Some(owner_uid) = session.get_str("owner_uid").ok().map(str::to_owned) else { continue; };
                            let generation = session.get_i64("generation").unwrap_or_default();
                            if generation <= 0 { continue; }
                            let task_key = format!("live:{owner_uid}");
                            let worker_state = state.clone();
                            let worker_id = format!("{host}:{process}:{}", {
                                nonce = nonce.wrapping_add(1);
                                nonce
                            });
                            let _started = state.task_supervisor.spawn(task_key, move |task_cancellation| async move {
                                run_live_owner(worker_state, owner_uid, generation, worker_id, task_cancellation).await;
                            });
                        }
                    }
                    Err(error) => tracing::warn!(error=%error, "Live supervisor could not read session cursor"),
                },
                Err(error) => tracing::warn!(error=%error, "Live supervisor could not read armed sessions"),
            }
            tokio::select! {
                _ = cancellation.changed() => break,
                _ = tokio::time::sleep(std::time::Duration::from_millis(LIVE_POLL_MS)) => {}
            }
        }
    });
}

async fn run_live_owner(
    state: AppState,
    owner_uid: String,
    generation: i64,
    worker_id: String,
    mut cancellation: tokio::sync::watch::Receiver<bool>,
) {
    let controls: Collection<Document> = state.database.collection("live_controls");
    loop {
        if *cancellation.borrow() { break; }
        let now_ms = chrono::Utc::now().timestamp_millis();
        let session = match controls.find_one(doc! {
            "owner_uid": &owner_uid,
            "generation": generation,
            "desired_state": "running",
            "execution_enabled": true,
            "execution_mode": "live"
        }, None).await {
            Ok(Some(session)) => session,
            Ok(None) => break,
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, "Live session state unavailable; failing closed");
                break;
            }
        };
        let selected_brokers = session.get_array("selected_broker_ids")
            .ok().map(|values| values.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect::<Vec<_>>())
            .unwrap_or_default();
        let selected_accounts = session.get_array("selected_account_ids")
            .ok().map(|values| values.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect::<Vec<_>>())
            .unwrap_or_default();
        let selected_instruments = session.get_array("selected_instruments")
            .ok().map(|values| values.iter().filter_map(|value| value.as_str().map(|value| value.to_ascii_uppercase())).collect::<HashSet<_>>())
            .unwrap_or_default();
        let scope = session.get_str("scanner_instrument_scope").unwrap_or("selected_only");
        if selected_brokers.is_empty() || selected_accounts.is_empty() || selected_instruments.is_empty() {
            let _ = stop_live_for_broker_disconnect(&controls, &owner_uid, generation, now_ms).await;
            break;
        }
        let account_filter = match crate::scanner_worker::scanner_account_filter(
            &owner_uid, &selected_brokers, Some(&selected_accounts),
        ) {
            Ok(filter) => filter,
            Err(error) => {
                tracing::error!(owner_uid=%owner_uid, error, "Live account selection is invalid; stopping Live");
                let _ = stop_live_for_broker_disconnect(&controls, &owner_uid, generation, now_ms).await;
                break;
            }
        };
        let accounts = match state.broker_accounts.find(account_filter, None).await {
            Ok(cursor) => match cursor.try_collect::<Vec<Document>>().await {
                Ok(accounts) => accounts,
                Err(error) => {
                    tracing::error!(error=%error, owner_uid=%owner_uid, "Live broker account cursor failed");
                    Vec::new()
                }
            },
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, "Live broker account lookup failed");
                Vec::new()
            }
        };
        if !broker_gate_passes(selected_accounts.len(), accounts.len()) {
            tracing::error!(owner_uid=%owner_uid, selected=selected_accounts.len(), healthy=accounts.len(),
                "Live stopped because a selected broker account disconnected or became unhealthy");
            let _ = stop_live_for_broker_disconnect(&controls, &owner_uid, generation, now_ms).await;
            break;
        }
        let claimed = controls.update_one(
            live_claim_filter(&owner_uid, generation, &worker_id, now_ms),
            doc! { "$set": {
                "lease_owner": &worker_id,
                "lease_generation": generation,
                "lease_expires_at_ms": now_ms + LIVE_LEASE_MS,
                "heartbeat_at_ms": now_ms,
                "status": "running",
                "worker_instance": &worker_id,
                "live_trading_enabled": true
            }},
            None,
        ).await;
        if !matches!(claimed, Ok(result) if result.matched_count == 1) {
            tokio::select! {
                _ = cancellation.changed() => break,
                _ = tokio::time::sleep(std::time::Duration::from_millis(LIVE_POLL_MS)) => {}
            }
            continue;
        }
        let selected = selected_instruments.clone();
        crate::scanner_worker::dispatch_live_state_paced_decisions_for_owner(
            &state, &controls, &owner_uid, &worker_id, generation, &accounts, &selected, scope,
        ).await;
        let refreshed_at = chrono::Utc::now().timestamp_millis();
        let renewed = controls.update_one(
            live_control_filter(&owner_uid, generation, &worker_id, refreshed_at),
            doc! { "$set": {
                "heartbeat_at_ms": refreshed_at,
                "lease_expires_at_ms": refreshed_at + LIVE_LEASE_MS,
                "status": "running"
            }},
            None,
        ).await;
        if !matches!(renewed, Ok(result) if result.matched_count == 1) {
            tracing::warn!(owner_uid=%owner_uid, generation, "Live lease was lost; stopping this task");
            break;
        }
        tokio::select! {
            _ = cancellation.changed() => break,
            _ = tokio::time::sleep(std::time::Duration::from_millis(LIVE_POLL_MS)) => {}
        }
    }
    if let Ok(Some(current)) = controls.find_one(
        doc! { "owner_uid": &owner_uid, "lease_owner": &worker_id },
        None,
    ).await {
        let desired = current.get_str("desired_state").unwrap_or("stopped");
        let current_status = current.get_str("status").unwrap_or_default();
        let final_status = if current_status == "error" {
            "error"
        } else if desired == "paused" {
            "paused"
        } else if desired == "running" {
            "recovering"
        } else {
            "stopped"
        };
        let _ = controls.update_one(
            doc! { "owner_uid": &owner_uid, "lease_owner": &worker_id },
            doc! { "$set": {
                "status": final_status,
                "lease_owner": mongodb::bson::Bson::Null,
                "lease_expires_at_ms": 0_i64,
                "updated_at_ms": chrono::Utc::now().timestamp_millis()
            }},
            None,
        ).await;
    }
}

#[cfg(test)]
mod tests {
    use super::{broker_gate_passes, live_claim_filter, live_control_filter};
    use mongodb::bson::doc;

    #[test]
    fn live_broker_gate_fails_closed_when_any_selected_account_disconnects() {
        assert!(!broker_gate_passes(0, 0));
        assert!(broker_gate_passes(1, 1));
        assert!(broker_gate_passes(3, 3));
        assert!(!broker_gate_passes(2, 1));
        assert!(!broker_gate_passes(1, 0));
    }

    #[test]
    fn live_claim_requires_explicit_armed_live_state() {
        let filter = live_claim_filter("owner-1", 9, "live-worker", 1_800_000_000_000);
        assert_eq!(filter.get_str("desired_state"), Ok("running"));
        assert_eq!(filter.get_bool("execution_enabled"), Ok(true));
        assert_eq!(filter.get_str("execution_mode"), Ok("live"));
        assert_eq!(filter.get_i64("generation"), Ok(9));
        assert!(filter.get_array("$or").is_ok());
    }

    #[test]
    fn live_lease_fence_requires_current_generation_and_unexpired_lease() {
        let filter = live_control_filter("owner-1", 9, "live-worker", 1_800_000_000_000);
        assert_eq!(filter.get_str("owner_uid"), Ok("owner-1"));
        assert_eq!(filter.get_i64("generation"), Ok(9));
        assert_eq!(filter.get_i64("lease_generation"), Ok(9));
        assert_eq!(filter.get_str("lease_owner"), Ok("live-worker"));
        assert_eq!(filter.get_bool("execution_enabled"), Ok(true));
        assert_eq!(filter.get_str("execution_mode"), Ok("live"));
        assert!(filter.get_document("lease_expires_at_ms").unwrap().get_i64("$gt").is_ok());
        let mut stopped = filter.clone();
        stopped.insert("desired_state", "stopped");
        assert_ne!(stopped, doc! { "owner_uid": "owner-1" });
    }
}
