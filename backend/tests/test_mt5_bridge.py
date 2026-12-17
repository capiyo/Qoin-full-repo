"""Mock-only tests for the Windows MT5 bridge; no terminal or broker is used."""
import copy
import importlib.util
import os
import sys
import types
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

MODULE_PATH = Path(__file__).resolve().parents[1] / "mt5-bridge" / "mt5_bridge.py"
SPEC = importlib.util.spec_from_file_location("qoin_mt5_bridge", MODULE_PATH)
BRIDGE = importlib.util.module_from_spec(SPEC)
assert SPEC and SPEC.loader
SPEC.loader.exec_module(BRIDGE)


class FakeDuplicateKey(Exception):
    code = 11000


class FakeCollection:
    """In-memory stand-in for Mongo unique indexes and durable reservation writes."""

    def __init__(self):
        self.documents = {}
        self.indexes = []
        self.write_concern = None

    def with_options(self, **kwargs):
        self.write_concern = kwargs.get("write_concern")
        return self

    def create_index(self, keys, **kwargs):
        self.indexes.append((keys, kwargs))
        return kwargs.get("name", "fake_index")

    def insert_one(self, document):
        client_id = document["client_order_id"]
        comment_key = (
            document["broker_id"], document["account_id"], document["broker_comment"]
        )
        duplicate_comment = any(
            (item["broker_id"], item["account_id"], item["broker_comment"]) == comment_key
            for item in self.documents.values()
        )
        if client_id in self.documents or duplicate_comment:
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


class FakeModificationCollection:
    def __init__(self):
        self.documents = {}

    def insert_one(self, document):
        key = document["_id"]
        if key in self.documents:
            raise FakeDuplicateKey("E11000 duplicate key")
        self.documents[key] = copy.deepcopy(document)
        return SimpleNamespace(inserted_id=key)

    def find_one(self, query):
        return copy.deepcopy(self.documents.get(query.get("_id")))

    def update_one(self, query, update):
        document = self.documents.get(query.get("_id"))
        if not document or any(document.get(k) != v for k, v in query.items() if k != "_id"):
            return SimpleNamespace(matched_count=0)
        document.update(copy.deepcopy(update.get("$set", {})))
        return SimpleNamespace(matched_count=1)


_DEFAULT_ORDER_RESULT = object()


class FakeTerminal:
    TRADE_ACTION_DEAL = 1
    TRADE_ACTION_PENDING = 5
    TRADE_ACTION_MODIFY = 7
    TRADE_ACTION_REMOVE = 8
    TRADE_ACTION_SLTP = 6
    ORDER_TYPE_BUY = 0
    ORDER_TYPE_SELL = 1
    ORDER_TYPE_BUY_LIMIT = 2
    ORDER_TYPE_SELL_LIMIT = 3
    ORDER_TYPE_BUY_STOP = 4
    ORDER_TYPE_SELL_STOP = 5
    ORDER_TYPE_BUY_STOP_LIMIT = 6
    ORDER_TYPE_SELL_STOP_LIMIT = 7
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
    POSITION_TYPE_BUY = 0
    POSITION_TYPE_SELL = 1

    def __init__(self, result=_DEFAULT_ORDER_RESULT):
        self.result = (
            SimpleNamespace(retcode=self.TRADE_RETCODE_DONE, order=12345, deal=0)
            if result is _DEFAULT_ORDER_RESULT
            else result
        )
        self.send_count = 0
        self.request = None
        self.on_send = None
        self.positions = []
        self.orders = []

    DEAL_TYPE_BUY = 0
    DEAL_TYPE_SELL = 1

    def history_deals_get(self, _start, _end):
        return []

    def symbol_info_tick(self, _symbol):
        return SimpleNamespace(ask=100.2, bid=100.0)
    def symbol_info(self, _symbol):
        return SimpleNamespace(point=0.00001, trade_stops_level=0)

    def positions_get(self, ticket=None):
        return [position for position in self.positions if ticket is None or position.ticket == ticket]

    def orders_get(self, ticket=None):
        return [order for order in self.orders if ticket is None or order.ticket == ticket]

    def order_check(self, _request):
        return SimpleNamespace(retcode=0)

    def order_calc_margin(self, _order_type, _symbol, _volume, price):
        self.margin_request = (_order_type, _symbol, _volume, price)
        return 12.5

    def account_info(self):
        return SimpleNamespace(currency="USD")

    def order_send(self, request):
        self.send_count += 1
        self.request = request
        if self.on_send:
            self.on_send(request)
        return self.result


class Mt5BridgeTests(unittest.TestCase):
    def test_account_identity_requires_exact_provider_server_and_login(self):
        account = SimpleNamespace(login=77, server="Exness-MT5Trial")
        terminal = SimpleNamespace(account_info=lambda: account)
        with patch.object(BRIDGE, "require_terminal", return_value=terminal), \
             patch.dict(BRIDGE.ACCOUNT_MAP, {"exness":["77"]}, clear=True), \
             patch.dict(BRIDGE.SERVER_MAP, {"exness":["Exness-MT5Trial"]}, clear=True):
            self.assertEqual(BRIDGE.account_for("exness", "77"), (terminal, account))

        with patch.object(BRIDGE, "require_terminal", return_value=terminal), \
             patch.dict(BRIDGE.ACCOUNT_MAP, {"exness":["77"]}, clear=True), \
             patch.dict(BRIDGE.SERVER_MAP, {"exness":["Exness-MT5Real"]}, clear=True):
            with self.assertRaisesRegex(PermissionError, "trade server"):
                BRIDGE.account_for("exness", "77")

        with patch.object(BRIDGE, "require_terminal", return_value=terminal), \
             patch.dict(BRIDGE.ACCOUNT_MAP, {"exness":["77"]}, clear=True), \
             patch.dict(BRIDGE.SERVER_MAP, {}, clear=True):
            with self.assertRaisesRegex(PermissionError, "server names are not configured"):
                BRIDGE.account_for("exness", "77")

        with patch.object(BRIDGE, "require_terminal", return_value=terminal), \
             patch.dict(BRIDGE.ACCOUNT_MAP, {"hfm":["77"]}, clear=True), \
             patch.dict(BRIDGE.SERVER_MAP, {"hfm":["HFM-Demo"]}, clear=True):
            with self.assertRaisesRegex(PermissionError, "trade server"):
                BRIDGE.account_for("hfm", "77")

        with patch.object(BRIDGE, "require_terminal", return_value=terminal), \
             patch.dict(BRIDGE.ACCOUNT_MAP, {"exness":["77"], "hfm":["77"]}, clear=True), \
             patch.dict(BRIDGE.SERVER_MAP, {
                 "exness":["Exness-MT5Trial"], "hfm":["Exness-MT5Trial"],
             }, clear=True):
            with self.assertRaisesRegex(PermissionError, "ambiguous"):
                BRIDGE.account_for("exness", "77")

    def test_account_snapshot_fails_closed_when_daily_deal_history_is_unavailable(self):
        account = SimpleNamespace(
            login=77, currency="USD", balance=1000, equity=1000,
            margin_free=900, trade_allowed=True, trade_expert=True,
        )
        class SnapshotTerminal:
            def account_info(self): return account
            def positions_get(self): return []
            def orders_get(self): return []
            def history_deals_get(self, _start, _end): return None
            def terminal_info(self): return SimpleNamespace(connected=True)
        with patch.object(BRIDGE, "account_for", return_value=(SnapshotTerminal(), account)):
            with self.assertRaisesRegex(RuntimeError, "daily execution history"):
                BRIDGE.snapshot("hfm", "77")

    def test_account_snapshot_fails_closed_when_open_position_cannot_be_valued(self):
        account = SimpleNamespace(
            login=77, currency="USD", balance=1000, equity=1000,
            margin_free=900, trade_allowed=True, trade_expert=True,
        )
        class SnapshotTerminal:
            def account_info(self): return account
            def positions_get(self):
                return [SimpleNamespace(symbol="EURUSD", volume=0.1, profit=0, swap=0)]
            def orders_get(self): return []
            def symbol_info(self, _symbol): return None
            def symbol_info_tick(self, _symbol): return None
            def history_deals_get(self, _start, _end): return []
            def terminal_info(self): return SimpleNamespace(connected=True)
        with patch.object(BRIDGE, "account_for", return_value=(SnapshotTerminal(), account)):
            with self.assertRaisesRegex(RuntimeError, "value every open position"):
                BRIDGE.snapshot("hfm", "77")

    def test_bridge_provider_allowlist_matches_supported_mt5_catalogue(self):
        self.assertEqual(BRIDGE.SUPPORTED_BROKERS, {
            "exness", "hfm", "xm", "fxpesa", "fxtm", "pepperstone",
            "ic_markets", "windsor", "ingot_ke", "admirals", "fp_markets",
            "ava_trade_kenya",
        })
        self.assertNotIn("oanda", BRIDGE.SUPPORTED_BROKERS)
        self.assertNotIn("binance_spot", BRIDGE.SUPPORTED_BROKERS)

    def test_pending_order_modification_is_durable_and_preserves_unspecified_levels(self):
        terminal = FakeTerminal()
        order = SimpleNamespace(
            ticket=12345, symbol="EURUSD", state=0, type=FakeTerminal.ORDER_TYPE_BUY_LIMIT, price_open=1.1,
            sl=1.09, tp=1.12, type_time=0, time_expiration=0,
        )
        terminal.orders = [order]
        journal = FakeModificationCollection()
        account = SimpleNamespace(login=77)
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"), \
             patch.object(BRIDGE, "order_modification_keys", return_value=journal):
            payload = {"idempotency_key":"modify-123456789", "stop_loss":"1.095"}
            receipt = BRIDGE.modify_order("hfm", "77", "12345", payload)
            replay = BRIDGE.modify_order("hfm", "77", "12345", payload)
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(terminal.request["action"], terminal.TRADE_ACTION_MODIFY)
        self.assertEqual(terminal.request["price"], 1.1)
        self.assertEqual(terminal.request["sl"], 1.095)
        self.assertEqual(terminal.request["tp"], 1.12)
        self.assertNotIn("stoplimit", terminal.request)
        self.assertEqual(receipt, replay)
        self.assertEqual(receipt["status"], "modification_acknowledged")
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"), \
             patch.object(BRIDGE, "order_modification_keys", return_value=journal):
            with self.assertRaises(BRIDGE.IdempotencyConflict):
                BRIDGE.modify_order("hfm", "77", "12345", {
                    "idempotency_key":"modify-123456789", "take_profit":"1.13",
                })
        self.assertEqual(terminal.send_count, 1)

    def test_stop_limit_pending_amendment_preserves_execution_limit_price(self):
        terminal = FakeTerminal()
        terminal.orders = [SimpleNamespace(
            ticket=12345, symbol="EURUSD", state=0,
            type=FakeTerminal.ORDER_TYPE_BUY_STOP_LIMIT,
            price_open=1.1, price_stoplimit=1.095,
            sl=1.09, tp=1.12, type_time=0, time_expiration=0,
        )]
        journal = FakeModificationCollection()
        account = SimpleNamespace(login=77)
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"), \
             patch.object(BRIDGE, "order_modification_keys", return_value=journal):
            BRIDGE.modify_order("hfm", "77", "12345", {
                "idempotency_key":"modify-stoplimit-123", "stop_loss":"1.095",
            })
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(terminal.request["action"], terminal.TRADE_ACTION_MODIFY)
        self.assertEqual(terminal.request["price"], 1.1)
        self.assertEqual(terminal.request["stoplimit"], 1.095)

    def test_pending_order_entry_price_amendment_is_tick_aligned_and_market_side_checked(self):
        terminal = FakeTerminal()
        terminal.orders = [SimpleNamespace(
            ticket=12345, symbol="EURUSD", state=0, type=FakeTerminal.ORDER_TYPE_BUY_LIMIT,
            price_open=1.1, sl=1.09, tp=1.12, type_time=0, time_expiration=0,
        )]
        journal = FakeModificationCollection()
        account = SimpleNamespace(login=77)
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"), \
             patch.object(BRIDGE, "order_modification_keys", return_value=journal):
            BRIDGE.modify_order("hfm", "77", "12345", {
                "idempotency_key":"modify-price-123", "price":"1.099",
            })
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(terminal.request["price"], 1.099)
        self.assertEqual(terminal.request["sl"], 1.09)
        self.assertEqual(terminal.request["tp"], 1.12)

        invalid_terminal = FakeTerminal()
        invalid_terminal.orders = [SimpleNamespace(
            ticket=12346, symbol="EURUSD", state=0, type=FakeTerminal.ORDER_TYPE_BUY_LIMIT,
            price_open=1.1, sl=0, tp=0, type_time=0, time_expiration=0,
        )]
        invalid_journal = FakeModificationCollection()
        with patch.object(BRIDGE, "account_for", return_value=(invalid_terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-2"), \
             patch.object(BRIDGE, "order_modification_keys", return_value=invalid_journal):
            with self.assertRaisesRegex(ValueError, "wrong side of the live market"):
                BRIDGE.modify_order("hfm", "77", "12346", {
                    "idempotency_key":"modify-price-invalid-123", "price":"100.3",
                })
        self.assertEqual(invalid_terminal.send_count, 0)

    def test_ambiguous_pending_order_modification_is_never_dispatched_twice(self):
        terminal = FakeTerminal(result=SimpleNamespace(retcode=10006))
        terminal.orders = [SimpleNamespace(
            ticket=12345, symbol="EURUSD", state=0, type=FakeTerminal.ORDER_TYPE_BUY_LIMIT,
            price_open=1.1, sl=1.09, tp=1.12, type_time=0, time_expiration=0,
        )]
        journal = FakeModificationCollection()
        account = SimpleNamespace(login=77)
        payload = {"idempotency_key":"modify-ambiguous-123", "stop_loss":"1.095"}
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"), \
             patch.object(BRIDGE, "order_modification_keys", return_value=journal):
            with self.assertRaisesRegex(RuntimeError, "outcome is unconfirmed"):
                BRIDGE.modify_order("hfm", "77", "12345", payload)
            with self.assertRaisesRegex(RuntimeError, "outcome is unresolved"):
                BRIDGE.modify_order("hfm", "77", "12345", payload)
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(next(iter(journal.documents.values()))["status"], "unknown")

    def test_pending_order_modification_reservation_failure_prevents_broker_send(self):
        terminal = FakeTerminal()
        terminal.orders = [SimpleNamespace(
            ticket=12345, symbol="EURUSD", state=0, type=FakeTerminal.ORDER_TYPE_BUY_LIMIT,
            price_open=1.1, sl=1.09, tp=1.12, type_time=0, time_expiration=0,
        )]
        account = SimpleNamespace(login=77)
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"), \
             patch.object(BRIDGE, "order_modification_keys", side_effect=RuntimeError("Mongo unavailable")):
            with self.assertRaisesRegex(RuntimeError, "Mongo unavailable"):
                BRIDGE.modify_order("hfm", "77", "12345", {
                    "idempotency_key":"modify-reserve-123", "stop_loss":"1.095",
                })
        self.assertEqual(terminal.send_count, 0)

    def test_pending_order_modification_rejects_protective_level_on_wrong_side(self):
        terminal = FakeTerminal()
        terminal.orders = [SimpleNamespace(
            ticket=12345, symbol="EURUSD", state=0, type=FakeTerminal.ORDER_TYPE_BUY_LIMIT,
            price_open=1.1, sl=1.09, tp=1.12, type_time=0, time_expiration=0,
        )]
        journal = FakeModificationCollection()
        account = SimpleNamespace(login=77)
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"), \
             patch.object(BRIDGE, "order_modification_keys", return_value=journal):
            with self.assertRaisesRegex(ValueError, "correct side"):
                BRIDGE.modify_order("hfm", "77", "12345", {
                    "idempotency_key":"modify-123456789", "stop_loss":"1.11",
                })
        self.assertEqual(terminal.send_count, 0)
        self.assertEqual(next(iter(journal.documents.values()))["status"], "rejected")

    def test_pending_order_modification_cannot_loosen_existing_buy_stop_loss(self):
        terminal = FakeTerminal()
        terminal.orders = [SimpleNamespace(
            ticket=12345, symbol="EURUSD", state=0, type=FakeTerminal.ORDER_TYPE_BUY_LIMIT,
            price_open=1.1, sl=1.09, tp=1.12, type_time=0, time_expiration=0,
        )]
        journal = FakeModificationCollection()
        account = SimpleNamespace(login=77)
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"), \
             patch.object(BRIDGE, "order_modification_keys", return_value=journal):
            with self.assertRaisesRegex(ValueError, "correct side"):
                BRIDGE.modify_order("hfm", "77", "12345", {
                    "idempotency_key":"modify-123456789", "stop_loss":"1.08",
                })
        self.assertEqual(terminal.send_count, 0)
        self.assertEqual(next(iter(journal.documents.values()))["status"], "rejected")

    def test_pending_order_modification_rejects_nonpositive_levels_before_dispatch(self):
        terminal = FakeTerminal()
        account = SimpleNamespace(login=77)
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"):
            with self.assertRaisesRegex(ValueError, "finite positive"):
                BRIDGE.modify_order("hfm", "77", "12345", {
                    "idempotency_key":"modify-123456789", "stop_loss":"0",
                })
        self.assertEqual(terminal.send_count, 0)

    def test_open_position_protection_amendment_is_idempotent_and_preserves_other_level(self):
        terminal = FakeTerminal()
        terminal.positions = [SimpleNamespace(
            ticket=67890, symbol="EURUSD", type=FakeTerminal.POSITION_TYPE_BUY,
            price_current=1.1, sl=1.09, tp=1.12,
        )]
        journal = FakeModificationCollection()
        account = SimpleNamespace(login=77)
        payload = {"idempotency_key":"position-protect-123", "stop_loss":"1.095"}
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "order_modification_keys", return_value=journal):
            receipt = BRIDGE.modify_position_protection("hfm", "77", "67890", payload)
            replay = BRIDGE.modify_position_protection("hfm", "77", "67890", payload)
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(terminal.request["action"], terminal.TRADE_ACTION_SLTP)
        self.assertEqual(terminal.request["position"], 67890)
        self.assertEqual(terminal.request["sl"], 1.095)
        self.assertEqual(terminal.request["tp"], 1.12)
        self.assertEqual(receipt, replay)
        self.assertEqual(receipt["status"], "protection_acknowledged")

    def test_ambiguous_position_protection_amendment_is_never_dispatched_twice(self):
        terminal = FakeTerminal(result=SimpleNamespace(retcode=10006))
        terminal.positions = [SimpleNamespace(
            ticket=67890, symbol="EURUSD", type=FakeTerminal.POSITION_TYPE_BUY,
            price_current=1.1, sl=1.09, tp=1.12,
        )]
        journal = FakeModificationCollection()
        account = SimpleNamespace(login=77)
        payload = {"idempotency_key":"position-protect-ambiguous", "stop_loss":"1.095"}
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "order_modification_keys", return_value=journal):
            with self.assertRaisesRegex(RuntimeError, "outcome is unconfirmed"):
                BRIDGE.modify_position_protection("hfm", "77", "67890", payload)
            with self.assertRaisesRegex(RuntimeError, "outcome is unresolved"):
                BRIDGE.modify_position_protection("hfm", "77", "67890", payload)
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(next(iter(journal.documents.values()))["status"], "unknown")

    def test_open_position_protection_cannot_loosen_existing_stop_or_send_for_closed_position(self):
        terminal = FakeTerminal()
        terminal.positions = [SimpleNamespace(
            ticket=67890, symbol="EURUSD", type=FakeTerminal.POSITION_TYPE_BUY,
            price_current=1.1, sl=1.09, tp=1.12,
        )]
        journal = FakeModificationCollection()
        account = SimpleNamespace(login=77)
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "order_modification_keys", return_value=journal):
            with self.assertRaisesRegex(ValueError, "never loosen"):
                BRIDGE.modify_position_protection("hfm", "77", "67890", {
                    "idempotency_key":"position-protect-456", "stop_loss":"1.08",
                })
        self.assertEqual(terminal.send_count, 0)

    def test_cancel_requires_exact_active_bridge_owned_pending_order(self):
        terminal = FakeTerminal()
        terminal.orders = [SimpleNamespace(ticket=12345, symbol="EURUSD", state=0)]
        account = SimpleNamespace(login=77)
        collection = FakeCollection()
        collection.documents["client-order-1"] = {
            "client_order_id": "client-order-1", "broker_id": "hfm",
            "account_id": "77", "ticket": "12345", "broker_comment": "Qtest",
        }
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"), \
             patch.object(BRIDGE, "order_keys", return_value=collection):
            receipt = BRIDGE.cancel_order("hfm", "77", "12345")
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(terminal.request["order"], 12345)
        self.assertEqual(receipt["status"], "cancel_requested")
        self.assertEqual(collection.find_one({"client_order_id": "client-order-1"})["state"], "cancelled")

    def test_cancel_never_dispatches_when_pending_order_is_not_active(self):
        terminal = FakeTerminal()
        account = SimpleNamespace(login=77)
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"):
            with self.assertRaises(LookupError):
                BRIDGE.cancel_order("hfm", "77", "12345")
        self.assertEqual(terminal.send_count, 0)

    def test_cancel_rechecks_pending_order_immediately_before_dispatch(self):
        terminal = FakeTerminal()
        order = SimpleNamespace(ticket=12345, symbol="EURUSD", state=0)
        terminal.orders = [order]
        calls = {"count": 0}
        def disappears_on_second_read(ticket=None):
            calls["count"] += 1
            return [order] if calls["count"] == 1 else []
        terminal.orders_get = disappears_on_second_read
        account = SimpleNamespace(login=77)
        with patch.object(BRIDGE, "account_for", return_value=(terminal, account)), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="client-order-1"):
            with self.assertRaisesRegex(LookupError, "ceased to be active"):
                BRIDGE.cancel_order("hfm", "77", "12345")
        self.assertEqual(calls["count"], 2)
        self.assertEqual(terminal.send_count, 0)

    def test_client_order_comment_is_deterministic_and_mt5_safe(self):
        first = BRIDGE.comment_for("qoin-client-order-123")
        self.assertEqual(first, BRIDGE.comment_for("qoin-client-order-123"))
        self.assertTrue(first.startswith("Q"))
        self.assertLessEqual(len(first), 31)
        self.assertNotEqual(first, BRIDGE.comment_for("another-order"))

    def test_magic_is_stable_and_id_specific(self):
        client_id = "qoin-client-order-123"
        self.assertEqual(BRIDGE.magic_for(client_id), BRIDGE.magic_for(client_id))
        self.assertNotEqual(BRIDGE.magic_for(client_id), BRIDGE.magic_for("another-order"))

    def test_decimal_wire_values_preserve_decimal_precision(self):
        self.assertEqual(BRIDGE.decimal_text("0.0100"), "0.0100")
        self.assertEqual(
            BRIDGE.decimal_text("123456789.12345678"), "123456789.12345678"
        )

    def test_order_executions_reject_non_bridge_owned_ticket(self):
        with patch.object(BRIDGE, "_client_id_for_ticket", side_effect=LookupError("not bridge-owned")):
            with self.assertRaisesRegex(LookupError, "not bridge-owned"):
                BRIDGE.order_executions("hfm", "123456", "98765", 1_700_000_000_000, 1_700_000_060_000)

    def test_order_executions_are_sorted_and_report_cumulative_quantity(self):
        terminal = FakeTerminal()
        terminal.history_deals_get = lambda _start, _end: [
            SimpleNamespace(order=12345, type=terminal.DEAL_TYPE_BUY, ticket=2,
                volume=0.4, price=101.0, commission=-0.1, swap=0, fee=0, time_msc=2000),
            SimpleNamespace(order=12345, type=terminal.DEAL_TYPE_BUY, ticket=1,
                volume=0.6, price=100.0, commission=-0.2, swap=0, fee=0, time_msc=1000),
            SimpleNamespace(order=99999, type=terminal.DEAL_TYPE_BUY, ticket=3,
                volume=5, price=99.0, commission=0, swap=0, fee=0, time_msc=3000),
        ]
        with patch.object(BRIDGE, "account_for", return_value=(terminal, SimpleNamespace(currency="USD"))), \
             patch.object(BRIDGE, "_client_id_for_ticket", return_value="qoin-order-123"):
            reports = BRIDGE.order_executions("hfm", "123456", "12345", 1, 5000)
        self.assertEqual([item["execution_id"] for item in reports], ["1", "2"])
        self.assertEqual([item["cumulative_quantity"] for item in reports], ["0.6", "1.0"])
        self.assertEqual(reports[1]["last_fill_quantity"], "0.4")
        self.assertEqual(reports[0]["fee_amount"], "-0.2")

    def test_active_order_state_preserves_partial_fill_status(self):
        terminal = FakeTerminal()
        partial = SimpleNamespace(state=terminal.ORDER_STATE_PARTIAL)
        self.assertEqual(BRIDGE.order_state_name(terminal, partial), "partially_filled")
        filled = SimpleNamespace(state=terminal.ORDER_STATE_FILLED)
        self.assertEqual(BRIDGE.order_state_name(terminal, filled), "filled")

    def test_timestamp_is_positive_milliseconds(self):
        self.assertGreater(BRIDGE.now_ms(), 1_700_000_000_000)

    def test_instrument_paths_map_equities_etfs_and_derivatives_without_guessing_from_symbol(self):
        self.assertEqual(BRIDGE.asset_class_for_symbol_path("Stocks\\US\\Equities"), "equity")
        self.assertEqual(BRIDGE.asset_class_for_symbol_path("ETFs\\US"), "equity")
        self.assertEqual(BRIDGE.asset_class_for_symbol_path("Futures\\Index"), "derivative")
        self.assertEqual(BRIDGE.asset_class_for_symbol_path("Derivatives\\Options"), "derivative")
        self.assertEqual(BRIDGE.asset_class_for_symbol_path("Commodities\\Metals"), "commodity")
        self.assertEqual(BRIDGE.asset_class_for_symbol_path("Crypto"), "crypto")
        self.assertEqual(BRIDGE.asset_class_for_symbol_path("Forex\\Majors"), "forex")
        self.assertEqual(BRIDGE.asset_class_for_symbol_path(""), "other")

    def test_depth_rows_are_sorted_and_limited_to_top_twenty(self):
        rows = [
            SimpleNamespace(type=1, price=float(100-i), volume=1, volume_real=0)
            for i in range(25)
        ]
        rows += [
            SimpleNamespace(type=2, price=float(101+i), volume=2, volume_real=0)
            for i in range(25)
        ]
        bids, asks = BRIDGE.normalize_book_rows(rows, 1, 2)
        self.assertEqual(len(bids), 20)
        self.assertEqual(len(asks), 20)
        self.assertEqual(bids[0], [100.0, 1.0])
        self.assertEqual(asks[0], [101.0, 2.0])

    def test_missing_terminal_package_fails_closed(self):
        if BRIDGE.mt5 is None:
            with self.assertRaises(RuntimeError):
                BRIDGE.require_terminal()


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
            volume_min=0.01, volume_max=100.0, volume_step=0.01,
            filling_mode=3, visible=True, point=0.00001,
            trade_tick_size=0.00001, trade_stops_level=0,
        )

    def _submit(self, terminal, broker="hfm", account="123456", payload=None):
        with patch.object(BRIDGE, "order_keys", return_value=self.collection), \
             patch.object(
                 BRIDGE, "account_for",
                 return_value=(terminal, SimpleNamespace(login=account, server="mock")),
             ), \
             patch.object(BRIDGE, "symbol_for", return_value=self.info):
            return BRIDGE.submit_order(
                broker, account, payload if payload is not None else self.payload
            )

    def test_pending_margin_requires_the_order_native_price_not_reference_fallback(self):
        terminal = FakeTerminal()
        payload = {
            "order": {
                "instrument_id": "EURUSD", "quantity": "0.10",
                "side": "buy", "order_type": "limit",
                "limit_price": None,
            },
            "reference_price": "100.0",
        }
        with patch.object(BRIDGE, "account_for", return_value=(terminal, SimpleNamespace(login=77, currency="USD"))), \
             patch.object(BRIDGE, "symbol_for", return_value=self.info):
            with self.assertRaisesRegex(ValueError, "positive reference price"):
                BRIDGE.order_margin("hfm", "77", payload)
        self.assertFalse(hasattr(terminal, "margin_request"))

    def test_stop_limit_margin_uses_native_type_and_limit_execution_price(self):
        terminal = FakeTerminal()
        payload = {
            "order": {
                "instrument_id": "EURUSD", "quantity": "0.10",
                "side": "buy", "order_type": "stop_limit",
                "stop_price": "105.0", "limit_price": "104.5",
            },
            "reference_price": "104.5",
        }
        with patch.object(BRIDGE, "account_for", return_value=(terminal, SimpleNamespace(login=77, server="mock"))), \
             patch.object(BRIDGE, "symbol_for", return_value=self.info):
            result = BRIDGE.order_margin("hfm", "77", payload)
        self.assertEqual(result, {"margin":"12.5", "currency":"USD"})
        self.assertEqual(terminal.margin_request, (
            terminal.ORDER_TYPE_BUY_STOP_LIMIT, "EURUSD", 0.10, 104.5
        ))

    def test_stop_limit_orders_map_to_native_mt5_stoplimit_price(self):
        terminal = FakeTerminal()
        payload = copy.deepcopy(self.payload)
        payload["order"].update({
            "order_type": "stop_limit",
            "stop_price": "105.0",
            "limit_price": "104.5",
        })
        with patch.object(BRIDGE, "order_keys", return_value=self.collection), \
             patch.object(BRIDGE, "account_for", return_value=(terminal, SimpleNamespace(login="123456", server="mock"))), \
             patch.object(BRIDGE, "symbol_for", return_value=self.info):
            receipt = BRIDGE.submit_order("hfm", "123456", payload)
        self.assertEqual(receipt["status"], "accepted")
        self.assertEqual(terminal.request["action"], terminal.TRADE_ACTION_PENDING)
        self.assertEqual(terminal.request["type"], terminal.ORDER_TYPE_BUY_STOP_LIMIT)
        self.assertEqual(terminal.request["price"], 105.0)
        self.assertEqual(terminal.request["stoplimit"], 104.5)
        self.assertEqual(terminal.send_count, 1)

    def test_stop_limit_rejects_wrong_limit_side_before_broker_send(self):
        terminal = FakeTerminal()
        payload = copy.deepcopy(self.payload)
        payload["order"].update({
            "order_type": "stop_limit",
            "stop_price": "105.0",
            "limit_price": "105.5",
        })
        with self.assertRaisesRegex(ValueError, "below its stop trigger"):
            self._submit(terminal, payload=payload)
        self.assertEqual(terminal.send_count, 0)
        self.assertEqual(self.collection.documents, {})

    def test_invalid_protective_stop_is_rejected_before_mongo_reservation(self):
        terminal = FakeTerminal()
        payload = copy.deepcopy(self.payload)
        payload["protective_stop_price"] = "101.0"
        with self.assertRaisesRegex(ValueError, "on the loss side"):
            self._submit(terminal, payload=payload)
        self.assertEqual(terminal.send_count, 0)
        self.assertEqual(self.collection.documents, {})

    def test_reservation_precedes_send_and_retry_never_sends_twice(self):
        terminal = FakeTerminal()
        terminal.on_send = lambda _request: self.assertEqual(
            self.collection.documents[self.client_id]["state"], "submitting"
        )
        first = self._submit(terminal)
        second = self._submit(terminal)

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
        self._submit(terminal)
        changed = copy.deepcopy(self.payload)
        changed["order"]["quantity"] = "0.20"
        with self.assertRaises(BRIDGE.IdempotencyConflict):
            self._submit(terminal, payload=changed)
        self.assertEqual(terminal.send_count, 1)

    def test_unknown_send_outcome_is_never_resubmitted(self):
        terminal = FakeTerminal(result=None)
        with patch.object(BRIDGE, "_find_by_comment", return_value=None):
            with self.assertRaisesRegex(
                RuntimeError, "reservation retained for reconciliation"
            ):
                self._submit(terminal)
            with self.assertRaisesRegex(RuntimeError, "never resubmit automatically"):
                self._submit(terminal)
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(self.collection.documents[self.client_id]["state"], "unknown")

    def test_ambiguous_send_is_reconciled_by_comment_without_resubmission(self):
        terminal = FakeTerminal(result=None)
        found = SimpleNamespace(ticket=98765, state=0)
        with patch.object(BRIDGE, "_find_by_comment", return_value=None):
            with self.assertRaises(RuntimeError):
                self._submit(terminal)
        with patch.object(BRIDGE, "_find_by_comment", return_value=found):
            receipt = self._submit(terminal)

        self.assertEqual(receipt["broker_order_id"], "98765")
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(self.collection.documents[self.client_id]["state"], "accepted")

    def test_open_position_inventory_returns_normalized_complete_account_rows(self):
        terminal = FakeTerminal()
        terminal.positions = [SimpleNamespace(
            ticket=777, symbol="EURUSD", volume=0.25,
            type=terminal.POSITION_TYPE_BUY, price_open=1.08,
            price_current=1.081, profit=2.5, swap=-0.1, sl=1.07, tp=1.09,
        )]
        with patch.object(BRIDGE, "account_for", return_value=(terminal, SimpleNamespace(login=123456))):
            rows = BRIDGE.open_positions("hfm", "123456")
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["position_id"], "777")
        self.assertEqual(rows[0]["instrument_id"], "EURUSD")
        self.assertEqual(rows[0]["side"], "Buy")
        self.assertEqual(rows[0]["quantity"], "0.25")
        self.assertEqual(rows[0]["entry_price"], "1.08")
        self.assertEqual(rows[0]["unrealized_pnl"], "2.4")
        self.assertEqual(rows[0]["stop_loss"], "1.07")
        self.assertEqual(rows[0]["take_profit"], "1.09")
        self.assertGreater(rows[0]["observed_at_ms"], 0)

    def test_open_position_inventory_rejects_negative_protection_levels(self):
        terminal = FakeTerminal()
        terminal.positions = [SimpleNamespace(
            ticket=779, symbol="EURUSD", volume=0.1,
            type=terminal.POSITION_TYPE_BUY, price_open=1.08,
            price_current=1.081, profit=0.0, swap=0.0, sl=-1.0, tp=0.0,
        )]
        with patch.object(BRIDGE, "account_for", return_value=(terminal, SimpleNamespace(login=123456))):
            with self.assertRaisesRegex(RuntimeError, "invalid identity"):
                BRIDGE.open_positions("hfm", "123456")

    def test_open_position_inventory_rejects_unknown_side_and_nonfinite_values(self):
        terminal = FakeTerminal()
        terminal.positions = [SimpleNamespace(
            ticket=778, symbol="EURUSD", volume=0.1,
            type=99, price_open=1.08, price_current=1.081,
            profit=0.0, swap=0.0,
        )]
        with patch.object(BRIDGE, "account_for", return_value=(terminal, SimpleNamespace(login=123456))):
            with self.assertRaisesRegex(RuntimeError, "unsupported position side"):
                BRIDGE.open_positions("hfm", "123456")
        terminal.positions[0].type = terminal.POSITION_TYPE_BUY
        terminal.positions[0].profit = float("nan")
        with patch.object(BRIDGE, "account_for", return_value=(terminal, SimpleNamespace(login=123456))):
            with self.assertRaisesRegex(RuntimeError, "invalid identity"):
                BRIDGE.open_positions("hfm", "123456")

    def _close(self, terminal, key="qoin-close-001", volume=None):
        terminal.positions = [SimpleNamespace(
            ticket=777, symbol="EURUSD", volume=0.10,
            type=terminal.POSITION_TYPE_BUY,
        )]
        with patch.object(BRIDGE, "order_keys", return_value=self.collection), \
             patch.object(
                 BRIDGE, "account_for",
                 return_value=(terminal, SimpleNamespace(login="123456", server="mock")),
             ), \
             patch.object(BRIDGE, "symbol_for", return_value=self.info):
            return BRIDGE.close_position("hfm", "123456", "777", {
                "idempotency_key": key, "volume": volume,
            })

    def test_position_close_reserves_before_send_and_is_idempotent(self):
        terminal = FakeTerminal()
        terminal.on_send = lambda _request: self.assertEqual(
            self.collection.documents["close:qoin-close-001"]["state"], "submitting"
        )
        first = self._close(terminal)
        second = self._close(terminal)
        self.assertEqual(first, second)
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(terminal.request["position"], 777)
        self.assertEqual(terminal.request["type"], terminal.ORDER_TYPE_SELL)
        self.assertEqual(terminal.request["volume"], 0.10)
        self.assertEqual(self.collection.documents["close:qoin-close-001"]["state"], "accepted")

    def test_partial_position_close_is_reported_as_partially_filled(self):
        terminal = FakeTerminal(result=SimpleNamespace(
            retcode=FakeTerminal.TRADE_RETCODE_DONE_PARTIAL, order=12346, deal=0
        ))
        receipt = self._close(terminal, key="qoin-close-partial-001", volume="0.05")
        self.assertEqual(receipt["status"], "partially_filled")
        self.assertEqual(receipt["broker_order_id"], "12346")
        self.assertEqual(terminal.send_count, 1)
        self.assertEqual(
            self.collection.documents["close:qoin-close-partial-001"]["state"],
            "partially_filled",
        )
        with patch.object(BRIDGE, "order_keys", return_value=self.collection):
            self.assertEqual(
                BRIDGE._client_id_for_ticket("hfm", "123456", "12346"),
                "qoin-close-partial-001",
            )

    def test_position_close_rejects_volume_above_open_position(self):
        terminal = FakeTerminal()
        with self.assertRaisesRegex(ValueError, "outside the open position"):
            self._close(terminal, volume="0.20")
        self.assertEqual(terminal.send_count, 0)

    def test_ambiguous_position_close_is_never_submitted_twice(self):
        terminal = FakeTerminal(result=None)
        with self.assertRaisesRegex(RuntimeError, "ambiguous or rejected"):
            self._close(terminal)
        with self.assertRaisesRegex(RuntimeError, "never resubmit automatically"):
            self._close(terminal)
        self.assertEqual(terminal.send_count, 1)

    def test_client_order_id_is_globally_reserved_across_accounts(self):
        terminal = FakeTerminal()
        self._submit(terminal)
        with self.assertRaises(BRIDGE.IdempotencyConflict):
            self._submit(terminal, broker="xm", account="987654")
        self.assertEqual(terminal.send_count, 1)

    def test_reservation_failure_prevents_any_broker_send(self):
        class FailedReservationCollection(FakeCollection):
            def insert_one(self, _document):
                raise RuntimeError("MongoDB unavailable")

        self.collection = FailedReservationCollection()
        terminal = FakeTerminal()
        with self.assertRaisesRegex(RuntimeError, "broker send was not attempted"):
            self._submit(terminal)
        self.assertEqual(terminal.send_count, 0)

    def test_mongo_store_creates_unique_client_id_index_with_majority_write(self):
        collection = FakeCollection()
        metadata = FakeCollection()
        metadata.documents["sqlite_import_v1"] = {
            "_id": "sqlite_import_v1",
            "status": "complete",
            "schema_version": 1,
        }

        class FakeDatabase:
            def __getitem__(self, name):
                return metadata if name == "mt5_order_idempotency_meta" else collection

        class FakeMongoClient:
            def __init__(self, uri, **kwargs):
                self.uri = uri
                self.kwargs = kwargs

            def __getitem__(self, _name):
                return FakeDatabase()

            def close(self):
                pass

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
        }), patch.object(BRIDGE, "_ORDER_KEYS", None), patch.object(
            BRIDGE, "_MONGO_CLIENT", None
        ):
            actual = BRIDGE.order_keys()

        self.assertIs(actual, collection)
        client_index = next(
            kwargs for keys, kwargs in collection.indexes
            if keys == [("client_order_id", 1)]
        )
        self.assertTrue(client_index["unique"])
        self.assertEqual(client_index["name"], "uq_mt5_client_order_id")
        self.assertEqual(collection.write_concern, {"w": "majority", "j": True})

    def test_missing_migration_marker_blocks_mongo_order_store(self):
        collection = FakeCollection()
        metadata = FakeCollection()

        class FakeDatabase:
            def __getitem__(self, name):
                return metadata if name == "mt5_order_idempotency_meta" else collection

        class FakeMongoClient:
            def __init__(self, _uri, **_kwargs):
                pass

            def __getitem__(self, _name):
                return FakeDatabase()

            def close(self):
                self.closed = True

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
            with self.assertRaisesRegex(RuntimeError, "cutover is blocked"):
                BRIDGE.order_keys()


if __name__ == "__main__":
    unittest.main()
