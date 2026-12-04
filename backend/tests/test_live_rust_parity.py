from __future__ import annotations

import json
import math
import random
import shutil
import subprocess
import unittest
from pathlib import Path

from research.live_vector_reference import decide as python_decide


ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "Cargo.toml"
ORACLE = "decision_oracle"
FIELDS = (
    "score", "alignment", "angle_radians", "active_force_count",
    "attention", "attended_features", "pulse", "decision_vector",
    "magnitude", "interaction_contribution",
)


def build_cases():
    rng = random.Random(0xC0FFEE)
    patterns = [
        [3.0, 3.0, 0.0, -3.0, 0.0, 3.0, -3.0],
        [-3.0, -3.0, 0.0, 3.0, 0.0, -3.0, 3.0],
        [0.0] * 7,
        [1.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0],
    ]
    default_config = {
        "signal_threshold": 0.65,
        "input_clip": 3.0,
        "score_clip": 1.0,
        "top_k": 5,
        "min_alignment": 0.15,
        "max_angle_radians": 1.42,
        "volatility_dampener": 0.15,
        "interaction_coefficient": 0.025,
        "max_spread_bps": 25.0,
        "max_spread_age_ms": 30_000,
    }
    cases = []
    for index in range(672):
        values = patterns[index % len(patterns)] if index < 32 else [
            rng.uniform(-4.0, 4.0) for _ in range(7)
        ]
        config = dict(default_config)
        if index % 3 == 0:
            config["top_k"] = 1 + (index % 7)
        if index % 5 == 0:
            config["signal_threshold"] = rng.uniform(0.1, 0.95)
        if index % 7 == 0:
            config["interaction_coefficient"] = rng.uniform(-0.2, 0.2)
        spread = None if index % 37 == 0 else rng.uniform(0.0, 35.0)
        age = None if index % 41 == 0 else rng.randint(0, 40_000)
        if index in (0, 1, 2):
            spread, age = 1.0, 100
        elif index == 3:
            spread, age = None, 100
        observation = dict(zip(
            ("ofi", "liquidity", "volatility", "funding",
             "open_interest_change", "liquidation_pressure", "basis"),
            values,
        ))
        observation["spread_bps"] = spread
        observation["spread_age_ms"] = age
        cases.append({
            "input": observation,
            "config": config,
            "has_open_position": index % 2 == 0,
        })
    return cases


def assert_nested_close(testcase, expected, actual, path="value"):
    if isinstance(expected, list):
        testcase.assertIsInstance(actual, list, path)
        testcase.assertEqual(len(expected), len(actual), path)
        for index, (left, right) in enumerate(zip(expected, actual)):
            assert_nested_close(testcase, left, right, f"{path}[{index}]")
    elif isinstance(expected, (int, float)) and not isinstance(expected, bool):
        testcase.assertTrue(math.isclose(
            float(expected), float(actual), rel_tol=1e-11, abs_tol=1e-11
        ), f"{path}: expected {expected!r}, got {actual!r}")
    else:
        testcase.assertEqual(expected, actual, path)


@unittest.skipUnless(shutil.which("cargo"), "Rust toolchain is required; parity runs in the rust-engine CI job")
class LiveRustParityTests(unittest.TestCase):
    def test_python_reference_matches_authoritative_rust_decide(self):
        cases = build_cases()
        completed = subprocess.run(
            [
                "cargo", "run", "--quiet", "--manifest-path", str(MANIFEST),
                "-p", "qoin-vector-engine", "--example", ORACLE,
            ],
            input=json.dumps(cases, separators=(",", ":")),
            text=True,
            capture_output=True,
            cwd=ROOT,
            check=False,
            timeout=300,
        )
        self.assertEqual(
            completed.returncode, 0,
            f"Rust oracle failed ({completed.returncode}):\n{completed.stderr}",
        )
        rust_results = json.loads(completed.stdout)
        self.assertEqual(len(rust_results), len(cases))
        observed_decisions = set()
        for index, (case, rust_result) in enumerate(zip(cases, rust_results)):
            self.assertTrue(rust_result["ok"], f"Rust rejected case {index}: {rust_result}")
            expected = python_decide(
                case["input"], case["config"], case["has_open_position"]
            )
            actual = rust_result["signal"]
            observed_decisions.add(actual["decision"])
            self.assertEqual(expected["decision"], actual["decision"], f"case {index}")
            self.assertEqual(expected["action"], actual["action"], f"case {index}")
            for field in FIELDS:
                assert_nested_close(self, expected[field], actual[field], f"case {index}.{field}")
        self.assertTrue({"BUY", "SELL", "CLOSE", "WAIT"}.issubset(observed_decisions))


if __name__ == "__main__":
    unittest.main()
