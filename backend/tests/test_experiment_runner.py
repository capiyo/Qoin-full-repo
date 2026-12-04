import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from research.experiment_runner import expand_experiments, execute_experiments


def sample_config():
    return {
        "dataset": {
            "symbol": "EURUSD_FXPESA",
            "venue": "fxpesa",
            "from_ts_ms": 1_700_000_000_000,
            "to_ts_ms": 1_710_000_000_000,
        },
        "algorithms": [{"id": "qoin-vector-baseline", "version": "edge-map-v1"}],
        "execution_scenarios": [
            {"name": "base", "fee_bps": 8, "slippage_bps": 3},
            {"name": "stress", "fee_bps": 12, "slippage_bps": 6},
        ],
        "walk_forward": {"train_days": 60, "test_days": 14, "step_days": 14},
    }


class ExperimentRunnerTests(unittest.TestCase):
    def test_expansion_is_stable_and_covers_cartesian_matrix(self):
        first = expand_experiments(sample_config())
        second = expand_experiments(sample_config())
        self.assertEqual(len(first), 2)
        self.assertEqual([item["experiment_id"] for item in first],
                         [item["experiment_id"] for item in second])
        self.assertNotEqual(first[0]["experiment_id"], first[1]["experiment_id"])

    @patch("research.experiment_runner.persist_rust_experiment")
    @patch("research.experiment_runner.run_rust_walk_forward")
    @patch("research.experiment_runner.run_rust_backtest")
    def test_persists_failed_attempts_for_auditable_matrix_history(self, backtest, walk_forward, persist):
        backtest.side_effect = RuntimeError("historical replay unavailable")
        persist.return_value = {"persisted": True, "idempotent": False}
        with tempfile.TemporaryDirectory() as directory:
            records = execute_experiments(sample_config(), output_path=Path(directory) / "failed.jsonl")
        self.assertEqual(len(records), 2)
        self.assertTrue(all(record["status"] == "failed" for record in records))
        self.assertTrue(all(record["mongodb_persistence"]["persisted"] for record in records))
        self.assertTrue(all(record["persistence_status"] == "persisted" for record in records))
        self.assertEqual(persist.call_count, 2)
        walk_forward.assert_not_called()

    @patch("research.experiment_runner.persist_rust_experiment")
    @patch("research.experiment_runner.run_rust_walk_forward")
    @patch("research.experiment_runner.run_rust_backtest")
    def test_preserves_completed_research_when_mongodb_is_unavailable(self, backtest, walk_forward, persist):
        backtest.return_value = {"reproducibility": {"dataset_version": "sha256:example"}, "net_return_pct": 0.5}
        walk_forward.return_value = {"evaluation_mode": "fixed_algorithm_walk_forward"}
        persist.side_effect = RuntimeError("MongoDB unavailable")
        with tempfile.TemporaryDirectory() as directory:
            records = execute_experiments(sample_config(), output_path=Path(directory) / "unpersisted.jsonl")
        self.assertTrue(all(record["status"] == "completed" for record in records))
        self.assertTrue(all(record["persistence_status"] == "failed" for record in records))
        self.assertTrue(all("MongoDB unavailable" in record["mongodb_persistence_error"] for record in records))

    def test_rejects_missing_execution_scenarios(self):
        config = sample_config()
        config["execution_scenarios"] = []
        with self.assertRaises(ValueError):
            expand_experiments(config)

    @patch("research.experiment_runner.persist_rust_experiment")
    @patch("research.experiment_runner.run_rust_walk_forward")
    @patch("research.experiment_runner.run_rust_backtest")
    def test_delegates_every_experiment_to_rust_and_records_results(self, backtest, walk_forward, persist):
        backtest.return_value = {
            "symbol": "EURUSD_FXPESA",
            "reproducibility": {"dataset_version": "sha256:example"},
            "net_return_pct": 1.25,
        }
        walk_forward.return_value = {"evaluation_mode": "fixed_algorithm_walk_forward"}
        persist.return_value = {"persisted": True, "idempotent": False}
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "runs.jsonl"
            records = execute_experiments(sample_config(), output_path=output)
            lines = output.read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(records), 2)
        self.assertEqual(len(lines), 2)
        self.assertTrue(all(record["status"] == "completed" for record in records))
        self.assertEqual(backtest.call_count, 2)
        self.assertEqual(walk_forward.call_count, 2)
        self.assertEqual(persist.call_count, 2)
        self.assertTrue(all(record["mongodb_persistence"]["persisted"] for record in records))
        self.assertTrue(all(record["persistence_status"] == "persisted" for record in records))
        self.assertEqual(walk_forward.call_args.kwargs["multiple_testing_trials"], 2)
        self.assertEqual(walk_forward.call_args.kwargs["purge_ms"], 86_400_000)
        self.assertEqual(walk_forward.call_args.kwargs["embargo_ms"], 86_400_000)
        self.assertEqual(records[0]["reproducibility"]["dataset_version"], "sha256:example")
        self.assertEqual(len(records[0]["experiment_fingerprint"]), 64)


if __name__ == "__main__":
    unittest.main()
