"""One-time, read-only SQLite journal import for the Mongo-backed MT5 bridge.

This utility never modifies or deletes the source SQLite file. The bridge will
not submit orders until this import completes or an empty journal is explicitly
confirmed and the Mongo migration marker is written.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sqlite3
import sys
import time
from pathlib import Path


TABLE = "broker_order_keys"
MIGRATION_ID = "sqlite_import_v1"
MAGIC_BASE = 26012026


def now_ms() -> int:
    return time.time_ns() // 1_000_000


def read_legacy_rows(sqlite_path: Path, confirm_empty: bool) -> list[tuple]:
    if not sqlite_path.exists():
        if confirm_empty:
            return []
        raise RuntimeError(
            f"legacy SQLite journal does not exist at {sqlite_path}; "
            "use --confirm-empty only after verifying there was no prior journal"
        )

    uri = f"file:{sqlite_path.resolve().as_posix()}?mode=ro"
    connection = sqlite3.connect(uri, uri=True)
    try:
        table = connection.execute(
            "SELECT name FROM sqlite_master WHERE type='table' AND name=?",
            (TABLE,),
        ).fetchone()
        if table is None:
            if confirm_empty:
                return []
            raise RuntimeError(
                f"{TABLE} table is absent; verify this is the correct journal "
                "or explicitly confirm an empty journal"
            )
        rows = connection.execute(
            """
            SELECT broker_id, account_id, client_order_id, broker_comment,
                   state, ticket, receipt_json, updated_at_ms
            FROM broker_order_keys
            ORDER BY broker_id, account_id, client_order_id
            """
        ).fetchall()
        if not rows and not confirm_empty:
            raise RuntimeError(
                "legacy SQLite journal is empty; rerun with --confirm-empty "
                "only after verifying this is the correct file"
            )
        return rows
    finally:
        connection.close()


def validate_rows(rows: list[tuple]) -> list[dict]:
    imported = []
    seen_ids = set()
    seen_comments = set()
    for row in rows:
        broker_id, account_id, client_id, comment, state, ticket, receipt_json, updated_at_ms = row
        broker_id = str(broker_id).strip().lower()
        account_id = str(account_id).strip()
        client_id = str(client_id).strip()
        comment = str(comment).strip()
        state = str(state).strip().lower()
        if not broker_id or not account_id or not client_id or not comment or not state:
            raise RuntimeError("legacy journal contains a row with an empty identity/state field")
        if len(client_id) > 128:
            raise RuntimeError(f"legacy client_order_id exceeds 128 characters: {client_id!r}")
        if client_id in seen_ids:
            raise RuntimeError(
                f"legacy journal contains client_order_id {client_id!r} more than once "
                "across broker accounts; resolve this conflict before cutover"
            )
        comment_key = (broker_id, account_id, comment)
        if comment_key in seen_comments:
            raise RuntimeError(
                f"legacy journal contains duplicate broker comment {comment!r} "
                f"for {broker_id}/{account_id}"
            )
        seen_ids.add(client_id)
        seen_comments.add(comment_key)
        receipt = None
        if receipt_json:
            try:
                receipt = json.loads(receipt_json)
            except (TypeError, json.JSONDecodeError) as error:
                raise RuntimeError(
                    f"legacy receipt JSON is invalid for client_order_id {client_id!r}"
                ) from error
            if not isinstance(receipt, dict):
                raise RuntimeError(
                    f"legacy receipt is not an object for client_order_id {client_id!r}"
                )
        updated = int(updated_at_ms or 0)
        imported.append({
            "broker_id": broker_id,
            "account_id": account_id,
            "client_order_id": client_id,
            "broker_comment": comment,
            # Existing broker requests used the old fixed magic value.
            "magic": MAGIC_BASE,
            "request_fingerprint": None,
            "request": None,
            "state": state,
            "ticket": str(ticket) if ticket not in (None, "") else None,
            "receipt": receipt,
            "legacy_imported": True,
            "legacy_state": state,
            "created_at_ms": updated,
            "updated_at_ms": updated,
        })
    return imported


def source_fingerprint(rows: list[tuple]) -> str:
    canonical = json.dumps(rows, sort_keys=True, separators=(",", ":"), default=str)
    return "sha256:" + hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def migrate(sqlite_path: Path, confirm_empty: bool) -> dict:
    rows = read_legacy_rows(sqlite_path, confirm_empty)
    records = validate_rows(rows)
    fingerprint = source_fingerprint(rows)

    uri = os.getenv("QOIN_MONGODB_URI", "").strip()
    if not uri:
        raise RuntimeError("QOIN_MONGODB_URI is required for the migration")
    from pymongo import ASCENDING, MongoClient
    from pymongo.write_concern import WriteConcern

    client = MongoClient(uri, serverSelectionTimeoutMS=5_000, appname="QoinMT5JournalMigration")
    try:
        database_name = os.getenv("QOIN_MONGODB_DATABASE", "qoin").strip() or "qoin"
        collection_name = os.getenv("QOIN_MT5_IDEMPOTENCY_COLLECTION", "mt5_order_idempotency").strip()
        if not collection_name or not collection_name.replace("_", "").isalnum():
            raise RuntimeError("invalid QOIN_MT5_IDEMPOTENCY_COLLECTION")
        write_concern = WriteConcern(w="majority", j=True)
        collection = database = client[database_name]
        keys = database[collection_name].with_options(write_concern=write_concern)
        metadata = database["mt5_order_idempotency_meta"].with_options(write_concern=write_concern)

        keys.create_index(
            [("client_order_id", ASCENDING)],
            unique=True,
            name="uq_mt5_client_order_id",
        )
        keys.create_index(
            [("broker_id", ASCENDING), ("account_id", ASCENDING), ("broker_comment", ASCENDING)],
            unique=True,
            name="uq_mt5_comment_per_account",
        )
        keys.create_index(
            [("broker_id", ASCENDING), ("account_id", ASCENDING), ("ticket", ASCENDING)],
            unique=True,
            partialFilterExpression={"ticket": {"$type": "string"}},
            name="uq_mt5_ticket_per_account",
        )

        marker = metadata.find_one({"_id": MIGRATION_ID})
        if marker and marker.get("status") == "complete":
            if marker.get("source_fingerprint") != fingerprint:
                raise RuntimeError(
                    "Mongo migration marker is already complete for a different SQLite source; "
                    "do not overwrite it"
                )
            return {
                "status": "already_complete",
                "rows": len(records),
                "source_fingerprint": fingerprint,
            }
        if marker and marker.get("source_fingerprint") != fingerprint:
            raise RuntimeError(
                "an incomplete migration marker exists for a different source; "
                "inspect it before retrying"
            )

        metadata.update_one(
            {"_id": MIGRATION_ID},
            {"$set": {
                "status": "in_progress",
                "schema_version": 1,
                "source_fingerprint": fingerprint,
                "source_row_count": len(records),
                "started_at_ms": now_ms(),
            }},
            upsert=True,
        )

        for record in records:
            existing = keys.find_one({"client_order_id": record["client_order_id"]})
            if existing:
                same_identity = (
                    existing.get("broker_id") == record["broker_id"]
                    and str(existing.get("account_id")) == record["account_id"]
                    and existing.get("broker_comment") == record["broker_comment"]
                )
                if not same_identity:
                    raise RuntimeError(
                        f"Mongo already contains a conflicting client_order_id "
                        f"{record['client_order_id']!r}"
                    )
                if existing.get("ticket") not in (None, record["ticket"]):
                    raise RuntimeError(
                        f"Mongo ticket conflicts for client_order_id {record['client_order_id']!r}"
                    )
                if existing.get("receipt") not in (None, record["receipt"]):
                    raise RuntimeError(
                        f"Mongo receipt conflicts for client_order_id {record['client_order_id']!r}"
                    )
                keys.update_one(
                    {"client_order_id": record["client_order_id"]},
                    {"$set": {
                        "legacy_imported": True,
                        "legacy_state": record["legacy_state"],
                        "migration_fingerprint": fingerprint,
                    }},
                )
                continue
            record["migration_fingerprint"] = fingerprint
            keys.insert_one(record)

        imported_count = keys.count_documents({
            "legacy_imported": True,
            "migration_fingerprint": fingerprint,
        })
        if imported_count != len(records):
            raise RuntimeError(
                f"migration verification mismatch: expected {len(records)} rows, "
                f"found {imported_count}"
            )

        metadata.update_one(
            {"_id": MIGRATION_ID},
            {"$set": {
                "status": "complete",
                "schema_version": 1,
                "source_fingerprint": fingerprint,
                "source_row_count": len(records),
                "verified_row_count": imported_count,
                "completed_at_ms": now_ms(),
                "source_kind": "sqlite_read_only" if rows else "explicit_empty_confirmation",
            }},
            upsert=True,
        )
        return {
            "status": "complete",
            "rows": imported_count,
            "source_fingerprint": fingerprint,
        }
    finally:
        client.close()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--sqlite-path",
        required=True,
        help="Existing legacy SQLite journal path; opened read-only and never modified",
    )
    parser.add_argument(
        "--confirm-empty",
        action="store_true",
        help="Explicitly confirm that a missing/empty legacy journal contains no prior order IDs",
    )
    args = parser.parse_args()
    try:
        result = migrate(Path(args.sqlite_path), args.confirm_empty)
    except Exception as error:
        print(f"MT5 journal migration blocked: {error}", file=sys.stderr)
        return 1
    print(json.dumps(result, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
