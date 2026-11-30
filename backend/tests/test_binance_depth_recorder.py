import unittest

from research.binance_depth_recorder import (
    apply_levels,
    book_metrics,
    top_of_book_ofi,
    event_is_contiguous,
    initial_event_bridges,
    normalize_liquidation_event,
)


class BinanceDepthRecorderTests(unittest.TestCase):
    def test_force_order_side_maps_to_liquidated_position(self):
        sell = normalize_liquidation_event({"E": 100, "o": {"S": "SELL", "T": 99, "i": 1}}, "BTCUSDT")
        buy = normalize_liquidation_event({"E": 101, "o": {"S": "BUY", "T": 100, "i": 2}}, "BTCUSDT")
        self.assertEqual(sell["liquidation_side"], "long")
        self.assertEqual(buy["liquidation_side"], "short")

    def test_first_event_must_bridge_snapshot_update_id(self):
        self.assertTrue(initial_event_bridges(100, {"U": 90, "u": 105}))
        self.assertFalse(initial_event_bridges(100, {"U": 101, "u": 105}))
        self.assertFalse(initial_event_bridges(100, {"U": 90, "u": 99}))

    def test_following_events_use_previous_final_update_id(self):
        self.assertTrue(event_is_contiguous(105, {"pu": 105}))
        self.assertFalse(event_is_contiguous(105, {"pu": 104}))

    def test_depth_updates_are_absolute_and_zero_deletes(self):
        book = {100.0: 2.0, 99.0: 3.0}
        apply_levels(book, [["100.0", "5.0"], ["99.0", "0"]])
        self.assertEqual(book, {100.0: 5.0})

    def test_top_of_book_metrics(self):
        bids = {100.0: 5.0, 99.0: 3.0}
        asks = {101.0: 4.0, 102.0: 2.0}
        result = book_metrics(bids, asks, levels=2)
        self.assertEqual(result["best_bid"], 100.0)
        self.assertEqual(result["best_ask"], 101.0)
        self.assertAlmostEqual(result["spread_bps"], (1 / 100.5) * 10_000)
        self.assertAlmostEqual(result["depth_imbalance"], 2 / 14)

    def test_best_quote_ofi_is_signed_and_bounded(self):
        previous_bids = {100.0: 2.0}
        previous_asks = {101.0: 2.0}
        current_bids = {100.0: 3.0}
        current_asks = {101.0: 1.0}
        positive = top_of_book_ofi(previous_bids, previous_asks, current_bids, current_asks)
        negative = top_of_book_ofi(current_bids, current_asks, previous_bids, previous_asks)
        self.assertEqual(positive, 1.0)
        self.assertEqual(negative, -1.0)
        self.assertEqual(top_of_book_ofi(previous_bids, previous_asks,
                                         previous_bids, previous_asks), 0.0)

    def test_invalid_levels_are_rejected(self):
        with self.assertRaises(ValueError):
            apply_levels({}, [["0", "2"]])
        with self.assertRaises(ValueError):
            book_metrics({}, {}, levels=0)


if __name__ == "__main__":
    unittest.main()
