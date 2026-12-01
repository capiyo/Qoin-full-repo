"""Pure helper tests for the Windows MT5 bridge (no terminal required)."""
import importlib.util
from pathlib import Path
import unittest
from types import SimpleNamespace

MODULE_PATH = Path(__file__).resolve().parents[1] / "mt5-bridge" / "mt5_bridge.py"
SPEC = importlib.util.spec_from_file_location("qoin_mt5_bridge", MODULE_PATH)
BRIDGE = importlib.util.module_from_spec(SPEC)
assert SPEC and SPEC.loader
SPEC.loader.exec_module(BRIDGE)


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
    def test_missing_terminal_package_fails_closed(self):
        if BRIDGE.mt5 is None:
            with self.assertRaises(RuntimeError):
                BRIDGE.require_terminal()


if __name__ == "__main__":
    unittest.main()
