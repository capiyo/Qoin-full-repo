//! Legacy scanner-born paper sessions are deliberately retired.
//!
//! Market-wide scanner discovery is not an owner's paper-account configuration.
//! Poke execution is handled by the authenticated owner's active PaperSession,
//! whose exact instruments, capital, costs and provider-derived activity settings
//! were explicitly configured before its workers were leased. This module only
//! fences and archives legacy scanner sessions created with synthetic identities.
use crate::{models::AppState, paper_session::PaperSession};
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Document};
use std::time::Duration;

async fn retire_legacy_scanner_sessions(s: &AppState) -> Result<usize, String> {
    let mut cursor = s.paper_sessions.find(
        doc! {
            "session_key": {"$regex": "^scanner:"},
            "active": true,
            "owner_uid": {"$type": "string"}
        },
        None,
    ).await.map_err(|error| format!("legacy scanner Poke query failed: {error}"))?;

    let mut retired = 0usize;
    while let Some(mut document) = cursor.try_next().await
        .map_err(|error| format!("legacy scanner Poke cursor failed: {error}"))?
    {
        let owner = document.get_str("owner_uid")
            .map_err(|error| format!("legacy scanner Poke owner is invalid: {error}"))?
            .to_owned();
        let session_key = document.get_str("session_key")
            .map_err(|error| format!("legacy scanner Poke session key is invalid: {error}"))?
            .to_owned();
        document.remove("_id");
        document.remove("owner_uid");
        document.remove("session_key");

        let mut paper: PaperSession = mongodb::bson::from_document(document)
            .map_err(|error| format!("legacy scanner Poke session decode failed: {error}"))?;
        let cycle_id = paper.cycle_id_owned();
        if !paper.is_active() && !paper.is_paused() {
            continue;
        }
        paper.stop();

        let mut stopped = mongodb::bson::to_document(&paper)
            .map_err(|error| format!("legacy scanner Poke archive encode failed: {error}"))?;
        stopped.insert("owner_uid", &owner);
        stopped.insert("session_key", &session_key);
        stopped.insert("scanner_retired_reason", "synthetic_scanner_identity_not_authorized");
        stopped.insert("scanner_retired_at_ms", chrono::Utc::now().timestamp_millis());

        let result = s.paper_sessions.replace_one(
            doc! {
                "owner_uid": &owner,
                "session_key": &session_key,
                "cycle_id": cycle_id.clone(),
                "active": true
            },
            stopped,
            None,
        ).await.map_err(|error| format!("legacy scanner Poke retirement persistence failed: {error}"))?;

        if result.matched_count == 1 {
            crate::handlers::stop_poke_worker_leases(s, &owner, cycle_id.as_deref()).await?;
            retired += 1;
        }
    }

    // Never retain a scanner-born local session as a fallback execution authority.
    s.scanner_paper_sessions.lock().await.clear();
    Ok(retired)
}

pub(crate) fn spawn_supervisor(s: AppState) {
    tokio::spawn(async move {
        loop {
            match retire_legacy_scanner_sessions(&s).await {
                Ok(retired) if retired > 0 => tracing::warn!(
                    retired,
                    "retired legacy scanner-born Poke sessions with synthetic identities"
                ),
                Ok(_) => {}
                Err(error) => tracing::error!(
                    %error,
                    "legacy scanner-born Poke retirement failed; retrying"
                ),
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn scanner_session_namespace_is_not_an_execution_authority() {
        let legacy_key = "scanner:provider:BTCUSDT";
        let owner_poke_key = "active";
        let card_poke_key = "card:provider:BTCUSDT";
        assert!(legacy_key.starts_with("scanner:"));
        assert!(!owner_poke_key.starts_with("scanner:"));
        assert!(!card_poke_key.starts_with("scanner:"));
    }
}
