import unittest
from dataclasses import replace

from dataclasses import asdict
import json
from pathlib import Path
import tempfile
from unittest.mock import patch

from research.feature_ablation import (
    build_report,
    build_dataset_report,
    cost_stress_report,
    decide_ablation,
    decide_without_attention,
    evaluate,
    exhaustive_ablation,
    feature_importance_report,
    generate_samples,
    load_samples_jsonl,
    main,
    pairwise_interactions,
    permute_feature,
    permutation_controls,
    walk_forward_feature_selection,
    Sample,
)
from research.vector_model import FEATURE_NAMES, decide


class FeatureAblationTests(unittest.TestCase):
    def test_full_feature_mask_matches_reference_decision(self):
        sample = generate_samples(seed=9, steps=2)[0]
        actual = decide_ablation(sample, FEATURE_NAMES)
        expected = decide(
            sample.order_flow_imbalance, sample.funding_rate, sample.spread_bps,
            sample.ewma_abs_return, sample.event_intensity,
            sample.liquidation_events, sample.last_liquidation_side,
        )
        self.assertEqual(actual["action"], expected["action"])
        self.assertEqual(actual["features"], expected["features"])

    def test_empty_subset_is_valid_and_abstains(self):
        sample = generate_samples(seed=2, steps=2)[0]
        result = decide_ablation(sample, ())
        self.assertEqual(result["action"], "wait")

    def test_liquidity_ablation_does_not_bypass_missing_spread_gate(self):
        sample = next(row for row in generate_samples(seed=18, steps=200) if row.spread_bps is None)
        features = tuple(name for name in FEATURE_NAMES if name != "liquidity_stress")
        result = decide_ablation(sample, features)
        self.assertEqual(result["action"], "wait")
        self.assertIn("spread missing", result["reason"])

    def test_no_attention_variant_preserves_features_and_safety_gates(self):
        sample = next(row for row in generate_samples(seed=19, steps=200) if row.spread_bps is None)
        decision = decide_without_attention(sample, FEATURE_NAMES)
        self.assertEqual(decision["action"], "wait")
        self.assertIn("spread missing", decision["reason"])
        self.assertEqual(decision["features"], decide_ablation(sample, FEATURE_NAMES)["features"])
        self.assertEqual(decision["attention"], [])

    def test_unknown_feature_is_rejected(self):
        sample = generate_samples(seed=2, steps=2)[0]
        with self.assertRaises(ValueError):
            decide_ablation(sample, ("not_a_qoin_feature",))

    def test_exhaustive_grid_contains_all_64_subsets(self):
        samples = generate_samples(seed=3, steps=20, planted_edge=0.5)
        results = exhaustive_ablation(samples)
        self.assertEqual(len(results), 64)
        self.assertEqual(len({result.enabled_features for result in results}), 64)

    def test_all_subsets_use_identical_sample_count_and_costs(self):
        samples = generate_samples(seed=4, steps=50, planted_edge=0.5)
        results = exhaustive_ablation(samples, round_trip_cost_bps=17.0)
        self.assertTrue(all(result.sample_count == 50 for result in results))

    def test_report_is_reproducible_and_discloses_synthetic_limit(self):
        a = build_report(seeds=2, steps=30, planted_edge=0.0)
        b = build_report(seeds=2, steps=30, planted_edge=0.0)
        self.assertEqual(a, b)
        self.assertEqual(a["subset_count"], 64)
        self.assertTrue(a["synthetic_data_only"])
        self.assertIn("do not establish", a["interpretation_warning"])
        self.assertIn("attention_comparison", a)
        self.assertEqual(len(a["attention_comparison"]["rows"]), 2)

    def test_permutation_preserves_targets_and_sample_count(self):
        samples = generate_samples(seed=8, steps=40, planted_edge=0.5)
        shuffled = permute_feature(samples, "order_flow_imbalance", seed=55)
        self.assertEqual(len(shuffled), len(samples))
        self.assertEqual([x.future_return_bps for x in shuffled], [x.future_return_bps for x in samples])
        self.assertEqual(sorted(x.order_flow_imbalance for x in shuffled),
                         sorted(x.order_flow_imbalance for x in samples))

    def test_liquidity_permutation_preserves_missing_spread_gate(self):
        samples = generate_samples(seed=10, steps=100)
        shuffled = permute_feature(samples, "liquidity_stress", seed=77)
        self.assertEqual([x.spread_bps is None for x in shuffled],
                         [x.spread_bps is None for x in samples])

    def test_permutation_controls_cover_each_feature(self):
        samples = generate_samples(seed=11, steps=50, planted_edge=0.5)
        controls = permutation_controls(samples, seed=12)
        self.assertEqual({row["permuted_feature"] for row in controls}, set(FEATURE_NAMES))

    def test_pairwise_interaction_grid_has_all_15_pairs(self):
        samples = generate_samples(seed=12, steps=30, planted_edge=0.5)
        interactions = pairwise_interactions(samples)
        self.assertEqual(len(interactions), 15)
        self.assertTrue(all("synergy_net_bps_per_sample" in row for row in interactions))

    def test_leave_one_out_and_single_feature_importance_cover_all_features(self):
        samples = generate_samples(seed=21, steps=40, planted_edge=0.5)
        report = feature_importance_report(samples)
        self.assertEqual(len(report["leave_one_out"]), len(FEATURE_NAMES))
        self.assertEqual(len(report["single_feature"]), len(FEATURE_NAMES))
        self.assertTrue(all("contribution_delta_bps_per_sample" in row
                            for row in report["leave_one_out"]))

    def test_walk_forward_selects_only_on_train_and_purges_test(self):
        samples = generate_samples(seed=22, steps=100, planted_edge=0.5)
        report = walk_forward_feature_selection(
            samples, train_size=30, test_size=10, purge=3, embargo=2
        )
        self.assertGreaterEqual(report["fold_count"], 3)
        for fold in report["folds"]:
            self.assertTrue(fold["selected_on_train_only"])
            self.assertGreaterEqual(
                fold["test_start_index"] - fold["train_end_index_exclusive"], 5
            )
        self.assertEqual(report["selection_trials_per_fold"], 64)
        expected_oos = sum(
            fold["test_end_index_exclusive"] - fold["test_start_index"]
            for fold in report["folds"]
        )
        self.assertEqual(report["out_of_sample_sample_count"], expected_oos)

    def test_walk_forward_gap_must_cover_forward_label_horizon(self):
        raw = generate_samples(seed=26, steps=100, planted_edge=0.5)
        samples = [replace(row, target_horizon_minutes=15, execution_delay_minutes=1)
                   for row in raw]
        with self.assertRaises(ValueError):
            walk_forward_feature_selection(samples, 30, 10, purge=8, embargo=2)
        report = walk_forward_feature_selection(samples, 30, 10, purge=16, embargo=2)
        self.assertGreaterEqual(report["fold_count"], 3)
        self.assertEqual(report["dsr_non_overlapping_stride_samples"], 16)
        self.assertEqual(
            report["dsr_observation_count"],
            (report["out_of_sample_sample_count"] + 15) // 16,
        )

    def test_first_fold_selection_is_independent_of_future_test_targets(self):
        samples = generate_samples(seed=23, steps=100, planted_edge=0.5)
        changed = [
            replace(sample, future_return_bps=sample.future_return_bps + 1000.0) if index >= 35 else sample
            for index, sample in enumerate(samples)
        ]
        kwargs = dict(train_size=30, test_size=10, purge=3, embargo=2)
        original = walk_forward_feature_selection(samples, **kwargs)
        perturbed = walk_forward_feature_selection(changed, **kwargs)
        self.assertEqual(original["folds"][0]["selected_features"],
                         perturbed["folds"][0]["selected_features"])

    def test_recorded_sample_jsonl_loads_and_enforces_time_order(self):
        first = Sample(0.2, 0.001, 2.0, 0.001, 3.0, 0, None, 4.0, timestamp_ms=1000)
        second = replace(first, timestamp_ms=2000)
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "samples.jsonl"
            path.write_text(json.dumps(asdict(first)) + "\n" + json.dumps(asdict(second)) + "\n",
                            encoding="utf-8")
            self.assertEqual(load_samples_jsonl(path), [first, second])
            path.write_text(json.dumps(asdict(second)) + "\n" + json.dumps(asdict(first)) + "\n",
                            encoding="utf-8")
            with self.assertRaises(ValueError):
                load_samples_jsonl(path)

    def test_recorded_dataset_report_runs_all_diagnostics(self):
        raw = generate_samples(seed=24, steps=60, planted_edge=0.5)
        samples = [replace(row, timestamp_ms=1_000_000 + index * 60_000)
                   for index, row in enumerate(raw)]
        report = build_dataset_report(samples)
        self.assertFalse(report["synthetic_data_only"])
        self.assertEqual(report["subset_count"], 64)
        self.assertIn("walk_forward", report)
        self.assertEqual(len(report["rows"]), 64)

    def test_cli_runs_recorded_data_input_mode(self):
        raw = generate_samples(seed=25, steps=60, planted_edge=0.5)
        samples = [replace(row, timestamp_ms=2_000_000 + index * 60_000)
                   for index, row in enumerate(raw)]
        with tempfile.TemporaryDirectory() as folder:
            input_path = Path(folder) / "samples.jsonl"
            output_path = Path(folder) / "report.json"
            input_path.write_text("".join(json.dumps(asdict(row)) + "\n" for row in samples),
                                  encoding="utf-8")
            with patch("sys.argv", ["feature_ablation", "--input", str(input_path),
                                    "--output", str(output_path)]):
                main()
            report = json.loads(output_path.read_text(encoding="utf-8"))
            self.assertFalse(report["synthetic_data_only"])
            self.assertEqual(report["subset_count"], 64)

    def test_cost_stress_keeps_signals_fixed_and_net_declines(self):
        samples = generate_samples(seed=27, steps=80, planted_edge=1.0)
        report = cost_stress_report(samples, base_cost_bps=14.0)
        self.assertEqual(len(report), 6)
        for strategy in ("full_model", "ofi_only"):
            rows = [row for row in report if row["strategy"] == strategy]
            self.assertEqual(len({row["trades"] for row in rows}), 1)
            self.assertGreater(rows[0]["net_bps_per_sample"], rows[1]["net_bps_per_sample"])
            self.assertGreater(rows[1]["net_bps_per_sample"], rows[2]["net_bps_per_sample"])

    def test_costs_reduce_net_return_by_exact_round_trip_amount(self):
        samples = generate_samples(seed=5, steps=100, planted_edge=1.0)
        free = evaluate(samples, FEATURE_NAMES, round_trip_cost_bps=0.0)
        costly = evaluate(samples, FEATURE_NAMES, round_trip_cost_bps=12.0)
        self.assertAlmostEqual(free.gross_bps_per_trade, costly.gross_bps_per_trade)
        self.assertAlmostEqual(free.net_bps_per_trade - costly.net_bps_per_trade, 12.0)


if __name__ == "__main__":
    unittest.main()
