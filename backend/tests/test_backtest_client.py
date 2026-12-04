import json
import unittest
from urllib.parse import parse_qs, urlparse
from unittest.mock import patch

from research.backtest_client import persist_rust_experiment, run_rust_backtest, run_rust_walk_forward


class FakeResponse:
    def __init__(self, value):
        self.value = value

    def __enter__(self):
        return self

    def __exit__(self, *_args):
        return False

    def read(self):
        return json.dumps(self.value).encode("utf-8")


class RustBacktestClientTests(unittest.TestCase):
    @patch("research.backtest_client.urlopen")
    def test_delegates_full_replay_to_rust_with_execution_assumptions(self, urlopen):
        expected = {"symbol": "BTCUSDT", "fills": [], "assumptions": {"fee_bps": 10.0}}
        urlopen.return_value = FakeResponse(expected)

        result = run_rust_backtest(
            symbol="BTCUSDT",
            venue="binance-usdm",
            from_ts_ms=1000,
            to_ts_ms=2000,
            limit=500,
            initial_capital=5000.0,
            fee_bps=8.0,
            slippage_bps=4.0,
            latency_ms=20,
            max_participation_rate=0.2,
            market_impact_bps=6.0,
            base_url="http://127.0.0.1:8081/",
        )

        self.assertEqual(result, expected)
        request = urlopen.call_args.args[0]
        self.assertEqual(request.full_url.split("?", 1)[0], "http://127.0.0.1:8081/internal/backtest")
        params = parse_qs(urlparse(request.full_url).query)
        self.assertEqual(params["symbol"], ["BTCUSDT"])
        self.assertEqual(params["venue"], ["binance-usdm"])
        self.assertEqual(params["latency_ms"], ["20"])
        self.assertEqual(params["max_participation_rate"], ["0.2"])

    @patch.dict("os.environ", {"QOIN_LEDGER_MAINTENANCE_TOKEN": "test-maintenance-token"})
    @patch("research.backtest_client.urlopen")
    def test_persists_immutable_experiment_with_maintenance_token(self, urlopen):
        urlopen.return_value = FakeResponse({
            "persisted": True, "experiment_id": "qoin-exp-123", "idempotent": False,
        })
        result = persist_rust_experiment(
            experiment_id="qoin-exp-123",
            experiment_fingerprint="a" * 64,
            manifest={"dataset": {"symbol": "EURUSD"}},
            result={"status": "completed"},
            base_url="http://127.0.0.1:8081",
        )
        self.assertTrue(result["persisted"])
        request = urlopen.call_args.args[0]
        self.assertEqual(request.full_url, "http://127.0.0.1:8081/internal/research/experiments")
        self.assertEqual(request.get_header("X-qoin-ledger-maintenance-token"), "test-maintenance-token")
        payload = json.loads(request.data.decode("utf-8"))
        self.assertEqual(payload["experiment_id"], "qoin-exp-123")
        self.assertEqual(payload["experiment_fingerprint"], "a" * 64)

    @patch.dict("os.environ", {}, clear=True)
    @patch("research.backtest_client.urlopen")
    def test_persistence_requires_maintenance_token(self, urlopen):
        with self.assertRaises(RuntimeError):
            persist_rust_experiment(
                experiment_id="qoin-exp-123",
                experiment_fingerprint="a" * 64,
                manifest={},
                result={},
            )
        urlopen.assert_not_called()

    @patch("research.backtest_client.urlopen")
    def test_invalid_replay_window_is_rejected_before_http(self, urlopen):
        with self.assertRaises(ValueError):
            run_rust_backtest(symbol="BTCUSDT", from_ts_ms=2000, to_ts_ms=1000)
        urlopen.assert_not_called()

    @patch("research.backtest_client.urlopen")
    def test_invalid_cost_assumptions_are_rejected(self, urlopen):
        with self.assertRaises(ValueError):
            run_rust_backtest(symbol="BTCUSDT", to_ts_ms=2000, slippage_bps=10000)
        urlopen.assert_not_called()

    @patch("research.backtest_client.urlopen")
    def test_walk_forward_uses_fixed_algorithm_and_chronological_windows(self, urlopen):
        expected = {"symbol": "EURUSD_FXPESA", "venue": "fxpesa", "folds": []}
        urlopen.return_value = FakeResponse(expected)
        result = run_rust_walk_forward(
            symbol="EURUSD_FXPESA", venue="fxpesa",
            from_ts_ms=1_700_000_000_000, to_ts_ms=1_710_000_000_000,
            train_days=60, test_days=14, step_days=14,
            algorithm_id="qoin-vector-baseline", algorithm_version="edge-map-v1",
            base_url="http://127.0.0.1:8081",
        )
        self.assertEqual(result, expected)
        request = urlopen.call_args.args[0]
        self.assertTrue(request.full_url.startswith("http://127.0.0.1:8081/internal/backtest/walk-forward?"))
        params = parse_qs(urlparse(request.full_url).query)
        self.assertEqual(params["train_days"], ["60"])
        self.assertEqual(params["test_days"], ["14"])
        self.assertEqual(params["algorithm_version"], ["edge-map-v1"])
        self.assertEqual(params["multiple_testing_trials"], ["1"])
        self.assertEqual(params["purge_ms"], ["86400000"])
        self.assertEqual(params["embargo_ms"], ["86400000"])

    @patch("research.backtest_client.urlopen")
    def test_walk_forward_rejects_invalid_windows_before_http(self, urlopen):
        with self.assertRaises(ValueError):
            run_rust_walk_forward(
                symbol="EURUSD", venue="fxpesa",
                from_ts_ms=1_700_000_000_000, to_ts_ms=1_710_000_000_000,
                train_days=0,
            )
        urlopen.assert_not_called()

    @patch("research.backtest_client.urlopen")
    def test_walk_forward_rejects_overlapping_test_windows(self, urlopen):
        with self.assertRaises(ValueError):
            run_rust_walk_forward(
                symbol="EURUSD", venue="fxpesa",
                from_ts_ms=1_700_000_000_000, to_ts_ms=1_710_000_000_000,
                test_days=14, step_days=7,
            )
        urlopen.assert_not_called()

    @patch("research.backtest_client.urlopen")
    def test_walk_forward_rejects_missing_purge_or_embargo(self, urlopen):
        with self.assertRaises(ValueError):
            run_rust_walk_forward(
                symbol="EURUSD", venue="fxpesa",
                from_ts_ms=1_700_000_000_000, to_ts_ms=1_710_000_000_000,
                purge_ms=0,
            )
        urlopen.assert_not_called()

    @patch("research.backtest_client.urlopen")
    def test_rejects_malformed_rust_response(self, urlopen):
        urlopen.return_value = FakeResponse({"symbol": "ETHUSDT"})
        with self.assertRaises(RuntimeError):
            run_rust_backtest(symbol="BTCUSDT", to_ts_ms=2000)


if __name__ == "__main__":
    unittest.main()
