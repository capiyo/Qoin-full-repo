import unittest

from research.live_engine_ablation import build_report


class LiveEngineAblationTests(unittest.TestCase):
    def test_null_and_planted_worlds_use_same_registered_strategies(self):
        report = build_report(seeds=2, steps=120, planted_strength=1.0)
        self.assertTrue(report["research_only"])
        self.assertTrue(report["synthetic_data_only"])
        self.assertEqual(report["trial_count"], 11)
        self.assertEqual(
            set(report["null_world"]),
            set(report["planted_edge_world"]),
        )
        self.assertIn("random_entry", report["trial_registry"])
        self.assertIn("full_attention", report["trial_registry"])
        self.assertIn("full_no_attention", report["trial_registry"])
        self.assertEqual(len(report["leave_one_out_delta_vs_full"]), 7)

    def test_higher_cost_stress_reduces_net_return_without_changing_trade_count(self):
        report = build_report(seeds=1, steps=100, planted_strength=0.5)
        normal = report["planted_edge_world"]["full_attention"]["1.0"]
        stressed = report["planted_edge_world"]["full_attention"]["1.5"]
        self.assertEqual(normal["trades"], stressed["trades"])
        expected = 0.5 * report["round_trip_cost_bps"] * normal["coverage"]
        self.assertAlmostEqual(
            normal["net_bps_per_sample"] - stressed["net_bps_per_sample"],
            expected,
            places=10,
        )

    def test_invalid_parameters_are_rejected(self):
        with self.assertRaises(ValueError):
            build_report(seeds=0, steps=100)
        with self.assertRaises(ValueError):
            build_report(seeds=1, steps=1)
        with self.assertRaises(ValueError):
            build_report(seeds=1, steps=100, round_trip_cost_bps=-1)


if __name__ == "__main__":
    unittest.main()
