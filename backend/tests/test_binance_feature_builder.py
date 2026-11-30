import csv
import json
import tempfile
import unittest
from pathlib import Path

from research.binance_feature_builder import build_samples, read_klines


class BinanceFeatureBuilderTests(unittest.TestCase):
    def _write_inputs(self, folder: Path):
        kline_path = folder / "klines.csv"
        with kline_path.open("w", encoding="utf-8", newline="") as stream:
            writer = csv.writer(stream)
            writer.writerow(["open_time", "open", "high", "low", "close", "volume",
                             "close_time", "quote_volume", "trades", "taker_buy_base",
                             "taker_buy_quote", "ignore"])
            for i in range(8):
                open_time = 1_000_000 + i * 60_000
                open_price = 100.0 + i
                close_price = open_price + 0.5
                writer.writerow([open_time, open_price, open_price + 1, open_price - 1,
                                 close_price, 10, open_time + 59_999, 1000, 100 + i,
                                 5, 500, 0])
        depth_path = folder / "depth.jsonl"
        depth_rows = [
            {"record_type": "depth_update", "event_time_ms": 1_059_999,
             "book_synced": True, "metrics": {"order_flow_imbalance": 0.4, "spread_bps": 2.0}},
            {"record_type": "depth_update", "event_time_ms": 1_119_999,
             "book_synced": False, "metrics": {"order_flow_imbalance": -1.0, "spread_bps": 99.0}},
            {"record_type": "depth_update", "event_time_ms": 1_179_999,
             "book_synced": True, "metrics": {"order_flow_imbalance": -0.2, "spread_bps": 3.0}},
        ]
        depth_path.write_text("".join(json.dumps(row) + "\n" for row in depth_rows), encoding="utf-8")
        funding_path = folder / "funding.jsonl"
        funding_path.write_text(json.dumps({"fundingTime": 1_000_000, "fundingRate": "0.001"}) + "\n",
                                encoding="utf-8")
        return kline_path, depth_path, funding_path

    def test_missing_minute_candle_is_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "gap.csv"
            with path.open("w", encoding="utf-8", newline="") as stream:
                writer = csv.writer(stream)
                writer.writerow(["open_time", "open", "high", "low", "close", "volume",
                                 "close_time", "quote_volume", "trades", "taker_buy_base",
                                 "taker_buy_quote", "ignore"])
                for index in (0, 2):
                    timestamp = 1_000_000 + index * 60_000
                    writer.writerow([timestamp, 100, 101, 99, 100, 10, timestamp + 59_999,
                                     1000, 100, 5, 500, 0])
            with self.assertRaises(ValueError):
                read_klines(path)

    def test_features_are_asof_and_future_return_uses_delayed_entry(self):
        with tempfile.TemporaryDirectory() as temp:
            kline, depth, funding = self._write_inputs(Path(temp))
            samples = build_samples(kline, depth, funding, horizon_minutes=1, execution_delay_minutes=0)
            self.assertGreater(len(samples), 0)
            first = samples[0]
            self.assertEqual(first.timestamp_ms, 1_059_999)
            self.assertAlmostEqual(first.order_flow_imbalance, 0.4)
            self.assertAlmostEqual(first.spread_bps, 2.0)
            self.assertAlmostEqual(first.funding_rate, 0.001)
            # Decision at bar 0 close; entry is next bar open, exit is next bar close.
            expected = ((101.5 / 101.0) - 1.0) * 10_000
            self.assertAlmostEqual(first.future_return_bps, expected)
            self.assertEqual(first.target_horizon_minutes, 1)
            self.assertEqual(first.execution_delay_minutes, 0)

    def test_unsynchronized_depth_updates_are_ignored(self):
        with tempfile.TemporaryDirectory() as temp:
            kline, depth, funding = self._write_inputs(Path(temp))
            samples = build_samples(kline, depth, funding, horizon_minutes=1, execution_delay_minutes=0)
            second = samples[1]
            third = samples[2]
            # The unsynchronized event is ignored; the later synchronized event is future data.
            self.assertAlmostEqual(second.order_flow_imbalance, 0.4)
            self.assertIsNone(second.spread_bps)
            self.assertAlmostEqual(third.order_flow_imbalance, -0.2)
            self.assertAlmostEqual(third.spread_bps, 3.0)

    def test_liquidation_pressure_is_asof_and_deduplicated_by_order(self):
        with tempfile.TemporaryDirectory() as temp:
            kline, depth, funding = self._write_inputs(Path(temp))
            liquidation = Path(temp) / "liquidations.jsonl"
            rows = [
                {"record_type": "liquidation_snapshot", "event_time_ms": 1_050_000,
                 "order_id": "L1", "liquidation_side": "long"},
                {"record_type": "liquidation_snapshot", "event_time_ms": 1_060_000,
                 "order_id": "L1", "liquidation_side": "long"},
                {"record_type": "liquidation_snapshot", "event_time_ms": 1_070_000,
                 "order_id": "S1", "liquidation_side": "short"},
            ]
            liquidation.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
            samples = build_samples(kline, depth, funding, horizon_minutes=1,
                                    execution_delay_minutes=0, liquidation_path=liquidation)
            self.assertEqual(samples[0].liquidation_events, 1)
            self.assertEqual(samples[0].last_liquidation_side, "long")
            self.assertEqual(samples[1].liquidation_events, 2)
            self.assertEqual(samples[1].last_liquidation_side, "short")

    def test_future_depth_and_funding_are_not_used(self):
        with tempfile.TemporaryDirectory() as temp:
            kline, depth, funding = self._write_inputs(Path(temp))
            with depth.open("a", encoding="utf-8") as stream:
                stream.write(json.dumps({
                    "record_type": "depth_update", "event_time_ms": 9_999_999,
                    "book_synced": True,
                    "metrics": {"order_flow_imbalance": 1.0, "spread_bps": 0.1},
                }) + "\n")
            with funding.open("a", encoding="utf-8") as stream:
                stream.write(json.dumps({"fundingTime": 9_999_999, "fundingRate": "0.5"}) + "\n")
            samples = build_samples(kline, depth, funding, horizon_minutes=1, execution_delay_minutes=0)
            self.assertAlmostEqual(samples[0].order_flow_imbalance, 0.4)
            self.assertAlmostEqual(samples[0].funding_rate, 0.001)

    def test_execution_delay_changes_target_entry(self):
        with tempfile.TemporaryDirectory() as temp:
            kline, depth, funding = self._write_inputs(Path(temp))
            immediate = build_samples(kline, depth, funding, horizon_minutes=1, execution_delay_minutes=0)
            delayed = build_samples(kline, depth, funding, horizon_minutes=1, execution_delay_minutes=1)
            self.assertNotAlmostEqual(immediate[0].future_return_bps, delayed[0].future_return_bps)


if __name__ == "__main__":
    unittest.main()
