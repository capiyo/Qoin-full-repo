"""Pure helper tests for the Windows MT5 bridge (no terminal required)."""
import importlib.util
import os
import sys
import types
import copy
from pathlib import Path
import unittest
from unittest.mock import patch
from unittest.mock import patch
from types import SimpleNamespace

MODULE_PATH = Path(__file__).resolve().parents[1] / "mt5-bridge" / "mt5_bridge.py"
SPEC = importlib.util.spec_from_file_location("qoin_mt5_bridge", MODULE_PATH)
BRIDGE = importlib.util.module_from_spec(SPEC)
assert SPEC and SPEC.loader
SPEC.loader.exec_module(BRIDGE)


class DuplicateKeyError(RuntimeError):
    code = 11000


class FakeReservationCollection:
    def __init__(self):
        self.records = {}

    def insert_one(self, document):
        key = document["client_order_id"]
        if key in self.records:
            raise DuplicateKeyError("E11000 duplicate client_order_id")
        self.records[key] = dict(document)

    def find_one(self, query):
        return self.records.get(query.get("client_order_id"))

    def update_one(self, query, update):
        record = self.records.get(query.get("client_order_id"))
        if record is not None and ("state" not in query or record.get("state") == query["state"]):
            record.update(update.get("$set", {}))


class FakeTerminal:
    TRADE_ACTION_DEAL = 1
    ORDER_TYPE_BUY = 2
    ORDER_TYPE_SELL = 3
    ORDER_TIME_GTC = 4
    ORDER_FILLING_RETURN = 5
    ORDER_FILLING_FOK = 6
    ORDER_FILLING_IOC = 7
    SYMBOL_FILLING_FOK = 1
    SYMBOL_FILLING_IOC = 2
    TRADE_RETCODE_DONE = 10009
    TRADE_RETCODE_PLACED = 10008
    TRADE_RETCODE_DONE_PARTIAL = 10010

    def __init__(self, collection, send_result=None):
        self.collection = collection
        self.send_result = send_result or SimpleNamespace(
            retcode=self.TRADE_RETCODE_DONE, order=98765, deal=0
        )
        self.send_calls = 0
        self.orders = []
        self.request_at_send = None

    def symbol_info_tick(self, _symbol):
        return SimpleNamespace(ask=101.0, bid=100.0)

    def order_check(self, _request):
        return SimpleNamespace(retcode=0)

    def order_send(self, request):
        # The durable reservation must already exist before the broker call.
        self.request_at_send = request
        self.send_calls += 1
        self.assert_reservation = bool(self.collection.records)
        if self.send_result is None:
            return None
        if getattr(self.send_result, "order", None):
            self.orders.append(SimpleNamespace(
                comment=request["comment"],
                ticket=self.send_result.order,
                state="accepted",
            ))
        return self.send_result

    def orders_get(self):
        return self.orders

    def history_orders_get(self, *_args):
        return []


class Mt5BridgeHelperTests(unittest.TestCase):
    def test_client_order_comment_is_deterministic_and_mt5_safe(self):
        first = BRIDGE.comment_for("qoin-client-order-123")
        second = BRIDGE.comment_for("qoin-client-order-123")
        self.assertEqual(first, second)
        self.assertTrue(first.startswith("Q"))
        self.assertLessEqual(len(first), 31)
        self.assertNotEqual(first, BRIDGE.comment_for("another-order"))

    def test_decimal_wire_values_preserve_decimal_precision(self):
        self.assertEqual(BRIDGE.decimal_text("0.0100"), "0.0100")
        self.assertEqual(BRIDGE.decimal_text("123456789.12345678"), "123456789.12345678")

    def test_timestamp_is_positive_milliseconds(self):
        self.assertGreater(BRIDGE.now_ms(), 1_700_000_000_000)

    def test_depth_rows_are_sorted_and_limited_to_top_twenty(self):
        rows = [SimpleNamespace(type=1, price=float(100-i), volume=1, volume_real=0) for i in range(25)]
        rows += [SimpleNamespace(type=2, price=float(101+i), volume=2, volume_real=0) for i in range(25)]
        bids, asks = BRIDGE.normalize_book_rows(rows, 1, 2)
        self.assertEqual(len(bids), 20)
        self.assertEqual(len(asks), 20)
        self.assertEqual(bids[0], [100.0, 1.0])
        self.assertEqual(asks[0], [101.0, 2.0])
    
    def _submit_fixture(self, collection, terminal, client_id="qoin-test-order-1"):
        info = SimpleNamespace(
            volume_min=0.01, volume_max=10.0, volume_step=0.01,
            filling_mode=FakeTerminal.SYMBOL_FILLING_FOK, visible=True,
        )
        payload = {
            "order": {
                "client_order_id": client_id,
                "instrument_id": "EURUSD",
                "quantity": "0.10",
                "side": "buy",
                "order_type": "market",
            },
            "protective_stop_price": "99.0",
        }
        with patch.object(BRIDGE, "account_for", return_value=(terminal, SimpleNamespace(login="123"))), \
             patch.object(BRIDGE, "symbol_for", return_value=info), \
             patch.object(BRIDGE, "order_keys", return_value=collection):
            return BRIDGE.submit_order("hfm", "123", payload)

    def test_mongo_reservation_exists_before_mock_broker_send(self):
        collection = FakeReservationCollection()
        terminal = FakeTerminal(collection)
        receipt = self._submit_fixture(collection, terminal)
        self.assertEqual(terminal.send_calls, 1)
        self.assertTrue(terminal.assert_reservation)
        self.assertEqual(collection.records["qoin-test-order-1"]["state"], "accepted")
        self.assertEqual(receipt["broker_order_id"], "98765")
        self.assertEqual(terminal.request_at_send["comment"], BRIDGE.comment_for("qoin-test-order-1"))
        self.assertEqual(terminal.request_at_send["magic"], BRIDGE.magic_for("qoin-test-order-1"))

    def test_duplicate_client_id_returns_receipt_without_second_send(self):
        collection = FakeReservationCollection()
        terminal = FakeTerminal(collection)
        first = self._submit_fixture(collection, terminal)
        second = self._submit_fixture(collection, terminal)
        self.assertEqual(first, second)
        self.assertEqual(terminal.send_calls, 1)

    def test_unknown_submission_reconciles_by_comment_without_resending(self):
        collection = FakeReservationCollection()
        terminal = FakeTerminal(collection)
        terminal.send_result = None
        with self.assertRaisesRegex(RuntimeError, "reservation retained for reconciliation"):
            self._submit_fixture(collection, terminal, "qoin-unknown-order")
        self.assertEqual(terminal.send_calls, 1)
        record = collection.records["qoin-unknown-order"]
        self.assertEqual(record["state"], "unknown")
        terminal.send_result = SimpleNamespace(
            retcode=FakeTerminal.TRADE_RETCODE_DONE, order=76543, deal=0
        )
        # Simulate the broker showing the original accepted order after a lost response.
        terminal.orders = [SimpleNamespace(
            comment=record["broker_comment"], ticket=76543, state="accepted"
        )]
        receipt = self._submit_fixture(collection, terminal, "qoin-unknown-order")
        self.assertEqual(receipt["broker_order_id"], "76543")
        self.assertEqual(terminal.send_calls, 1)

    def test_reservation_failure_never_calls_mock_broker(self):
        class FailedReservationCollection(FakeReservationCollection):
            def insert_one(self, _document):
                raise RuntimeError("MongoDB unavailable")

        collection = FailedReservationCollection()
        terminal = FakeTerminal(collection)
        with self.assertRaisesRegex(RuntimeError, "broker send was not attempted"):
            self._submit_fixture(collection, terminal, "qoin-no-reservation")
        self.assertEqual(terminal.send_calls, 0)


    def test_missing_terminal_package_fails_closed(self):
        if BRIDGE.mt5 is None:
            with self.assertRaises(RuntimeError):
                BRIDGE.require_terminal()


class FakeDuplicateKey(Exception):
    code = 11000


class FakeCollection:
    def __init__(self):
        self.documents = {}
        self.indexes = []

    def create_index(self, keys, **kwargs):
        self.indexes.append((keys, kwargs))
        return kwargs.get("name", "fake_index")

    def with_options(self, **kwargs):
        self.write_concern = kwargs.get("write_concern")
        return self

    def insert_one(self, document):
        client_id = document["client_order_id"]
        comment_key = (document["broker_id"], document["account_id"], document["broker_comment"])
        if client_id in self.documents or any(
            (item["broker_id"], item["account_id"], item["broker_comment"]) == comment_key
            for item in self.documents.values()
        ):
            raise FakeDuplicateKey("E11000 duplicate key")
        self.documents[client_id] = copy.deepcopy(document)
        return SimpleNamespace(inserted_id=client_id)

    def find_one(self, query):
        for document in self.documents.values():
            if all(document.get(key) == value for key, value in query.items()):
                return copy.deepcopy(document)
        return None

    def update_one(self, query, update):
        for document in self.documents.values():
            if all(document.get(key) == value for key, value in query.items()):
                document.update(copy.deepcopy(update.get("$set", {})))
                return SimpleNamespace(matched_count=1, modified_count=1)
        return SimpleNamespace(matched_count=0, modified_count=0)


class FakeTerminal:
    TRADE_ACTION_DEAL = 1
    TRADE_ACTION_PENDING = 5
    ORDER_TYPE_BUY = 0
    ORDER_TYPE_SELL = 1
    ORDER_TYPE_BUY_LIMIT = 2
    ORDER_TYPE_SELL_LIMIT = 3
    ORDER_TYPE_BUY_STOP = 4
    ORDER_TYPE_SELL_STOP = 5
    ORDER_TIME_GTC = 0
    ORDER_FILLING_FOK = 0
    ORDER_FILLING_IOC = 1
    ORDER_FILLING_RETURN = 2
    SYMBOL_FILLING_FOK = 1
    SYMBOL_FILLING_IOC = 2
    TRADE_RETCODE_DONE = 10009
    TRADE_RETCODE_PLACED = 10008
    TRADE_RETCODE_DONE_PARTIAL = 10010
    ORDER_STATE_FILLED = 1
    ORDER_STATE_CANCELED = 2
    ORDER_STATE_EXPIRED = 3
    ORDER_STATE_PARTIAL = 4
    ORDER_STATE_REJECTED = 5

    def __init__(self, result=None, collection=None, client_id=""):
        self.result = result if result is not None else SimpleNamespace(
            retcode=self.TRADE_RETCODE_DONE, order=12345, deal=0
        )
        self.collection = collection
        self.client_id = client_id
        self.send_count = 0
        self.request = None
        self.on_send = None

    def symbol_info_tick(self, _symbol):
        return SimpleNamespace(ask=100.2, bid=100.0)

    def order_check(self, _request):
        return SimpleNamespace(retcode=0)

    def order_send(self, request):
        self.send_count += 1
        self.request = request
        if self.on_send:
            self.on_send(request)
        return self.result


class Mt5MongoIdempotencyTests(unittest.TestCase):
    def setUp(self):
        self.collection = FakeCollection()
        self.client_id = "qoin-mt5-client-order-001"
        self.payload = {
            "order": {
                "client_order_id": self.client_id,
                "instrument_id": "EURUSD",
                "quantity": "0.10",
                "side": "buy",
                "order_type": "market",
                "reduce_only": False,
            },
            "protective_stop_price": "99.0",
        }
        self.info = SimpleNamespace(
            volume_min=0.01,
            volume_max=100.0,
            volume_step=0.01,
            filling_mode=3,
        )

    def _submit_context(self, terminal, broker="hfm", account="123456"):
        return (
            patch.object(BRIDGE, "order_keys", return_value=self.collection),
            patch.object(
                BRIDGE,
                "account_for",
                return_value=(terminal, SimpleNamespace(login=account, server="mock")),
            ),
            patch.object(BRIDGE, "symbol_for", return_value=self.info),
        )

    def test_reservation_precedes_send_and_retry_never_sends_twice(self):
        terminal = FakeTerminal(collection=self.collection, client_id=self.client_id)
        terminal.on_send = lambda _request: self.assertEqual(
            self.collection.documents[self.client_id]["state"], "submitting"
        )
        patches = self._submit_context(terminal)
        with patches[0], patches[1], patches[2]:
            first = BRIDGE.submit_order("hfm", "123456", self.payload)
            second = BRIDGE.submit_order("hfm", "123456", self.payload)

        self.assertEqual(first, second)
        self.assertEqual(terminal.send_count, 1)
        record = self.collection.documents[self.client_id]
        self.assertEqual(record["state"], "accepted")
        self.assertEqual(record["ticket"], "12345")
        self.assertEqual(terminal.request["comment"], BRIDGE.comment_for(self.client_id))
        self.assertEqual(terminal.request["magic"], BRIDGE.magic_for(self.client_id))
        self.assertEqual(record["magic"], BRIDGE.magic_for(self.client_id))

    def test_same_client_id_with_changed_request_is_a_conflict(self):
        terminal = FakeTerminal()
        patches = self._submit_context(terminal)
        with patches[0], patches[1], patches[2]:
            BRIDGE.submit_order("hfm", "123456", self.payload)
            changed = copy.deepcopy(self.payload)
            changed["order"]["quantity"] = "0.20"
            with self.assertRaises(BRIDGE.IdempotencyConflict):
                BRIDGE.submit_order("hfm", "123456", changed)
        self.assertEqual(terminal.send_count, 1)

    def test_unknown_send_outcome_is_never_resubmitted(self):
        terminal = FakeTerminal(result=None)
        patches = self._submit_context(terminal)
        with patches[0], patches[1], patches[2], patch.object(BRIDGE, "_find_by_comment", return_value=None):
            with self.assertRaisesRegex(RuntimeError, "reservation retained for reconciliation"):
                BRIDGE.submit_order("hfm", "123456", self.payload)
            with self.assertRaisesRegex(RuntimeError, "never resubmit automatically"):
                BRIDGE.submit_order("hfm", "123456", self.payload)
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(self.collection.documents[self.client_id]["state"], "unknown")

    def test_ambiguous_send_is_reconciled_by_comment_without_resubmission(self):
        terminal = FakeTerminal(result=None)
        found = SimpleNamespace(ticket=98765, state=0)
        patches = self._submit_context(terminal)
        with patches[0], patches[1], patches[2]:
            with patch.object(BRIDGE, "_find_by_comment", return_value=None):
                with self.assertRaises(RuntimeError):
                    BRIDGE.submit_order("hfm", "123456", self.payload)
            with patch.object(BRIDGE, "_find_by_comment", return_value=found):
                receipt = BRIDGE.submit_order("hfm", "123456", self.payload)
        self.assertEqual(receipt["broker_order_id"], "98765")
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(self.collection.documents[self.client_id]["state"], "accepted")

    def test_client_order_id_is_globally_reserved_across_accounts(self):
        terminal = FakeTerminal()
        patches = self._submit_context(terminal)
        with patches[0], patches[1], patches[2]:
            BRIDGE.submit_order("hfm", "123456", self.payload)
            with self.assertRaises(BRIDGE.IdempotencyConflict):
                BRIDGE.submit_order("xm", "987654", self.payload)
        self.assertEqual(terminal.send_count, 1)

    def test_magic_and_comment_are_stable_and_id_specific(self):
        self.assertEqual(BRIDGE.magic_for(self.client_id), BRIDGE.magic_for(self.client_id))
        self.assertNotEqual(BRIDGE.magic_for(self.client_id), BRIDGE.magic_for("another-id"))
        self.assertNotEqual(BRIDGE.comment_for(self.client_id), BRIDGE.comment_for("another-id"))

    def test_mongo_store_creates_unique_client_id_reservation_index(self):
        collection = FakeCollection()

        class FakeDatabase:
            def __getitem__(self, _name):
                return collection

        class FakeMongoClient:
            def __init__(self, uri, **kwargs):
                self.uri = uri
                self.kwargs = kwargs

            def __getitem__(self, _name):
                return FakeDatabase()

        pymongo_module = types.ModuleType("pymongo")
        pymongo_module.ASCENDING = 1
        pymongo_module.MongoClient = FakeMongoClient
        write_concern_module = types.ModuleType("pymongo.write_concern")
        write_concern_module.WriteConcern = lambda **kwargs: kwargs

        with patch.dict(sys.modules, {
            "pymongo": pymongo_module,
            "pymongo.write_concern": write_concern_module,
        }), patch.dict(os.environ, {
            "QOIN_MONGODB_URI": "mongodb://mock-host:27017",
            "QOIN_MONGODB_DATABASE": "qoin_test",
            "QOIN_MT5_IDEMPOTENCY_COLLECTION": "mt5_order_idempotency",
        }), patch.object(BRIDGE, "_ORDER_KEYS", None), patch.object(BRIDGE, "_MONGO_CLIENT", None):
            actual = BRIDGE.order_keys()

        self.assertIs(actual, collection)
        client_index = next(
            kwargs for keys, kwargs in collection.indexes
            if keys == [("client_order_id", 1)]
        )
        self.assertTrue(client_index["unique"])
        self.assertEqual(client_index["name"], "uq_mt5_client_order_id")
        self.assertEqual(collection.write_concern, {"w": "majority", "j": True})


if __name__ == "__main__":
    unittest.main()
