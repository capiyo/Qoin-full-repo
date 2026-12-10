"""Tests for the read-only legacy MT5 SQLite journal migration utility."""
import importlib.util
import json
import os
from pathlib import Path
import sqlite3
import sys
import tempfile
import types
import unittest
from unittest.mock import patch


MODULE_PATH = Path(__file__).resolve().parents[1] / "mt5-bridge" / "migrate_sqlite_idempotency.py"
SPEC = importlib.util.spec_from_file_location("qoin_mt5_migration", MODULE_PATH)
MIGRATION = importlib.util.module_from_spec(SPEC)
assert SPEC and SPEC.loader
SPEC.loader.exec_module(MIGRATION)


class FakeMongoCollection:
    def __init__(self):
        self.documents = {}
        self.indexes = []

    def with_options(self, **_kwargs):
        return self

    def create_index(self, keys, **kwargs):
        self.indexes.append((keys, kwargs))
        return kwargs.get("name", "fake_index")

    def insert_one(self, document):
        key = document.get("client_order_id", document.get("_id"))
        if key in self.documents:
            raise RuntimeError("E11000 duplicate key")
        self.documents[key] = dict(document)
        return type("InsertResult", (), {"inserted_id": key})()

    def find_one(self, query):
        for document in self.documents.values():
            if all(document.get(key) == value for key, value in query.items()):
                return dict(document)
        return None

    def update_one(self, query, update, upsert=False):
        for document in self.documents.values():
            if all(document.get(key) == value for key, value in query.items()):
                document.update(update.get("$set", {}))
                return type("UpdateResult", (), {"matched_count": 1, "modified_count": 1})()
        if upsert:
            document = dict(query)
            document.update(update.get("$set", {}))
            key = document.get("client_order_id", document.get("_id"))
            self.documents[key] = document
            return type("UpdateResult", (), {"matched_count": 0, "modified_count": 0, "upserted_id": key})()
        return type("UpdateResult", (), {"matched_count": 0, "modified_count": 0})()

    def count_documents(self, query):
        return sum(
            1 for document in self.documents.values()
            if all(document.get(key) == value for key, value in query.items())
        )


class FakeMongoDatabase:
    def __init__(self):
        self.collections = {}

    def __getitem__(self, name):
        return self.collections.setdefault(name, FakeMongoCollection())


class FakeMongoClient:
    database = FakeMongoDatabase()

    def __init__(self, _uri, **_kwargs):
        self.database = type(self).database

    def __getitem__(self, _name):
        return self.database

    def close(self):
        pass


def install_fake_pymongo():
    pymongo_module = types.ModuleType("pymongo")
    pymongo_module.ASCENDING = 1
    pymongo_module.MongoClient = FakeMongoClient
    write_concern_module = types.ModuleType("pymongo.write_concern")
    write_concern_module.WriteConcern = lambda **kwargs: kwargs
    return patch.dict(sys.modules, {
        "pymongo": pymongo_module,
        "pymongo.write_concern": write_concern_module,
    })


class Mt5MigrationTests(unittest.TestCase):
    def setUp(self):
        FakeMongoClient.database = FakeMongoDatabase()

    def _create_sqlite_journal(self, path: Path, rows):
        connection = sqlite3.connect(path)
        connection.execute("""
            CREATE TABLE broker_order_keys (
                broker_id TEXT NOT NULL,
                account_id TEXT NOT NULL,
                client_order_id TEXT NOT NULL,
                broker_comment TEXT NOT NULL,
                state TEXT NOT NULL,
                ticket TEXT,
                receipt_json TEXT,
                updated_at_ms INTEGER NOT NULL,
                PRIMARY KEY (broker_id, account_id, client_order_id),
                UNIQUE (broker_id, account_id, broker_comment)
            )
        """)
        connection.executemany(
            "INSERT INTO broker_order_keys VALUES(?,?,?,?,?,?,?,?)",
            rows,
        )
        connection.commit()
        connection.close()

    def test_imports_existing_journal_read_only_and_is_idempotent(self):
        with tempfile.TemporaryDirectory() as temp_dir:
            source = Path(temp_dir) / "orders.sqlite3"
            receipt = {
                "broker_id": "hfm",
                "account_id": "123456",
                "client_order_id": "legacy-client-1",
                "broker_order_id": "98765",
                "status": "accepted",
            }
            self._create_sqlite_journal(source, [(
                "hfm", "123456", "legacy-client-1", "Q0123456789abcdef01234567",
                "accepted", "98765", json.dumps(receipt), 1_800_000_000_000,
            )])
            before_mtime = source.stat().st_mtime_ns

            with install_fake_pymongo(), patch.dict(os.environ, {
                "QOIN_MONGODB_URI": "mongodb://mock-host:27017",
                "QOIN_MONGODB_DATABASE": "qoin_test",
                "QOIN_MT5_IDEMPOTENCY_COLLECTION": "mt5_order_idempotency",
            }):
                first = MIGRATION.migrate(source, confirm_empty=False)
                second = MIGRATION.migrate(source, confirm_empty=False)

            self.assertEqual(first["status"], "complete")
            self.assertEqual(first["rows"], 1)
            self.assertEqual(second["status"], "already_complete")
            self.assertEqual(source.stat().st_mtime_ns, before_mtime)

    def test_missing_or_empty_journal_requires_explicit_confirmation(self):
        with tempfile.TemporaryDirectory() as temp_dir:
            missing = Path(temp_dir) / "missing.sqlite3"
            with self.assertRaisesRegex(RuntimeError, "--confirm-empty"):
                MIGRATION.read_legacy_rows(missing, confirm_empty=False)
            self.assertEqual(MIGRATION.read_legacy_rows(missing, confirm_empty=True), [])

    def test_duplicate_client_ids_across_accounts_are_rejected(self):
        rows = [
            ("hfm", "111", "same-client-id", "Q111", "accepted", "1", None, 1),
            ("xm", "222", "same-client-id", "Q222", "accepted", "2", None, 2),
        ]
        with self.assertRaisesRegex(RuntimeError, "more than once"):
            MIGRATION.validate_rows(rows)

    def test_invalid_legacy_receipt_is_rejected(self):
        rows = [
            ("hfm", "111", "client-1", "Q111", "accepted", "1", "{not-json", 1),
        ]
        with self.assertRaisesRegex(RuntimeError, "receipt JSON is invalid"):
            MIGRATION.validate_rows(rows)


if __name__ == "__main__":
    unittest.main()
