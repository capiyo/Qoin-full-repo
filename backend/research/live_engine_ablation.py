"""Null and feature-ablation research for the live seven-force Rust engine.

The Python reference used here is checked against qoin-vector-engine::decide by
test_live_rust_parity.py. All generated outcomes are synthetic and research-only.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import json
import math
import random
from pathlib import Path
from statistics import mean

from research.live_vector_reference import decide


FEATURE_FIELDS = (
    "ofi",
    "liquidity",
    "volatility",
    "funding",
    "open_interest_change",
    "liquidation_pressure",
    "basis",
)
FEATURE_NAMES = (
    "order_flow_imbalance",
    "liquidity_imbalance",
    "volatility",
    "funding_pressure",
    "open_interest_change",
    "liquidation_pressure",
    "basis",
)
DIRECTIONAL_WEIGHTS = (0.30, 0.18, 0.0, -0.10, 0.0, 0.12, -0.08)
DEFAULT_CONFIG = {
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
COST_MULTIPLIERS = (1.0, 1.5, 2.0)


@dataclass(frozen=True)
class Sample:
    ofi: float
    liquidity: float
    volatility: float
    funding: float
    open_interest_change: float
    liquidation_pressure: float
    basis: float
    spread_bps: float | None
    spread_age_ms: int | None
    future_return_bps: float

    def observation(self, enabled: set[str] | None = None) -> dict:
        values = {
            "ofi": self.ofi,
            "liquidity": self.liquidity,
            "volatility": self.volatility,
            "funding": self.funding,
            "open_interest_change": self.open_interest_change,
            "liquidation_pressure": self.liquidation_pressure,
            "basis": self.basis,
            # Spread and quote age are independent execution-safety gates.
            "spread_bps": self.spread_bps,
            "spread_age_ms": self.spread_age_ms,
        }
        if enabled is not None:
            for feature in FEATURE_NAMES:
                if feature not in enabled:
                    values[FEATURE_FIELDS[FEATURE_NAMES.index(feature)]] = 0.0
        return values


def generate_samples(seed: int, steps: int, planted_strength: float) -> list[Sample]:
    if steps < 2 or not math.isfinite(planted_strength) or planted_strength < 0.0:
        raise ValueError("steps must be >= 2 and planted_strength must be finite and non-negative")
    rng = random.Random(seed)
    rows = []
    for _ in range(steps):
        ofi = rng.uniform(-1.0, 1.0)
        liquidity = rng.uniform(-1.0, 1.0)
        volatility = rng.uniform(0.0, 1.0)
        funding = rng.uniform(-1.0, 1.0)
        open_interest = rng.uniform(-1.0, 1.0)
        liquidation = rng.uniform(-1.0, 1.0)
        basis = rng.uniform(-1.0, 1.0)
        spread = None if rng.random() < 0.02 else rng.uniform(0.2, 25.0)
        age = None if rng.random() < 0.02 else rng.randint(50, 40_000)
        latent = sum(weight * value for weight, value in zip(
            DIRECTIONAL_WEIGHTS,
            (ofi, liquidity, volatility, funding, open_interest, liquidation, basis),
        ))
        # In the null world, future returns are independent of all features.
        # In the positive control, a known linear edge is planted in the Rust
        # engine's directional-force basis, not in its attention output.
        future_return = planted_strength * 80.0 * latent + rng.gauss(0.0, 8.0)
        rows.append(Sample(
            ofi, liquidity, volatility, funding, open_interest, liquidation,
            basis, spread, age, future_return,
        ))
    return rows


def _decision_actions(
    rows: list[Sample],
    enabled: set[str] | None,
    *,
    use_attention: bool,
) -> list[str]:
    return [
        decide(
            row.observation(enabled),
            DEFAULT_CONFIG,
            False,
            use_attention=use_attention,
        )["action"]
        for row in rows
    ]


def _evaluate_actions(rows: list[Sample], actions: list[str], cost_bps: float) -> dict:
    if len(rows) != len(actions):
        raise ValueError("actions must align one-to-one with samples")
    gross_returns = []
    net_returns = []
    counts = {"buy": 0, "sell": 0, "wait": 0}
    for row, action in zip(rows, actions):
        if action not in counts:
            raise ValueError(f"unsupported action: {action}")
        counts[action] += 1
        if action == "buy":
            gross = row.future_return_bps
        elif action == "sell":
            gross = -row.future_return_bps
        else:
            continue
        gross_returns.append(gross)
        net_returns.append(gross - cost_bps)
    trades = len(net_returns)
    return {
        "sample_count": len(rows),
        "trades": trades,
        "coverage": trades / len(rows),
        "gross_bps_per_trade": mean(gross_returns) if trades else 0.0,
        "net_bps_per_trade": mean(net_returns) if trades else 0.0,
        "gross_bps_per_sample": sum(gross_returns) / len(rows),
        "net_bps_per_sample": sum(net_returns) / len(rows),
        "win_rate": sum(value > 0.0 for value in net_returns) / trades if trades else 0.0,
        "action_counts": counts,
    }


def _strategy_actions(rows: list[Sample], seed: int) -> dict[str, list[str]]:
    all_features = set(FEATURE_NAMES)
    strategies = {
        "full_attention": _decision_actions(rows, all_features, use_attention=True),
        "full_no_attention": _decision_actions(rows, all_features, use_attention=False),
        "ofi_only": _decision_actions(rows, {"order_flow_imbalance"}, use_attention=True),
    }
    for feature in FEATURE_NAMES:
        strategies[f"without_{feature}"] = _decision_actions(
            rows, all_features - {feature}, use_attention=True
        )
    rng = random.Random(seed ^ 0xA5A5A5A5)
    strategies["random_entry"] = [
        "wait" if row.spread_bps is None or row.spread_bps > DEFAULT_CONFIG["max_spread_bps"]
        or row.spread_age_ms is None
        or row.spread_age_ms > DEFAULT_CONFIG["max_spread_age_ms"]
        else rng.choice(("buy", "sell"))
        for row in rows
    ]
    return strategies


def _average_metrics(rows: list[dict]) -> dict:
    numeric = (
        "sample_count", "trades", "coverage", "gross_bps_per_trade",
        "net_bps_per_trade", "gross_bps_per_sample", "net_bps_per_sample",
        "win_rate",
    )
    result = {key: mean(item[key] for item in rows) for key in numeric}
    result["action_counts"] = {
        action: round(mean(item["action_counts"][action] for item in rows))
        for action in ("buy", "sell", "wait")
    }
    return result


def build_report(
    *,
    seeds: int = 4,
    steps: int = 2000,
    planted_strength: float = 1.0,
    round_trip_cost_bps: float = 14.0,
) -> dict:
    if seeds < 1 or steps < 2:
        raise ValueError("seeds must be positive and steps must be >= 2")
    if not math.isfinite(round_trip_cost_bps) or round_trip_cost_bps < 0.0:
        raise ValueError("round_trip_cost_bps must be finite and non-negative")
    strategies = [
        "full_attention", "full_no_attention", "ofi_only", "random_entry",
        *(f"without_{feature}" for feature in FEATURE_NAMES),
    ]
    fingerprint_payload = {
        "schema_version": 1,
        "engine": "qoin-vector-engine-seven-force-v1",
        "config": DEFAULT_CONFIG,
        "strategies": strategies,
        "cost_multipliers": COST_MULTIPLIERS,
        "round_trip_cost_bps": round_trip_cost_bps,
        "seeds": seeds,
        "steps": steps,
        "planted_strength": planted_strength,
    }
    fingerprint = hashlib.sha256(
        json.dumps(fingerprint_payload, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()

    scenarios = {
        "null_world": 0.0,
        "planted_edge_world": planted_strength,
    }
    scenario_reports = {}
    for scenario, strength in scenarios.items():
        per_strategy_costs = {
            name: {str(multiplier): [] for multiplier in COST_MULTIPLIERS}
            for name in strategies
        }
        for seed in range(seeds):
            samples = generate_samples(seed + 10_000, steps, strength)
            actions = _strategy_actions(samples, seed + 20_000)
            for name in strategies:
                for multiplier in COST_MULTIPLIERS:
                    cost = round_trip_cost_bps * multiplier
                    per_strategy_costs[name][str(multiplier)].append(
                        _evaluate_actions(samples, actions[name], cost)
                    )
        scenario_reports[scenario] = {
            name: {
                multiplier: _average_metrics(results)
                for multiplier, results in costs.items()
            }
            for name, costs in per_strategy_costs.items()
        }

    base_cost_key = "1.0"
    null = scenario_reports["null_world"]
    planted = scenario_reports["planted_edge_world"]
    attention_delta = (
        planted["full_attention"][base_cost_key]["net_bps_per_sample"]
        - planted["full_no_attention"][base_cost_key]["net_bps_per_sample"]
    )
    return {
        "schema_version": 1,
        "experiment": "qoin_live_rust_engine_null_and_ablation",
        "engine": "qoin-vector-engine-seven-force-v1",
        "research_only": True,
        "synthetic_data_only": True,
        "rust_parity_reference": "backend/research/live_vector_reference.py",
        "execution_mode": "python_reference_after_rust_parity_gate",
        "parity_suite": "backend/tests/test_live_rust_parity.py",
        "seed_count": seeds,
        "steps_per_seed": steps,
        "trial_count": len(strategies),
        "trial_registry": strategies,
        "configuration_fingerprint": fingerprint,
        "round_trip_cost_bps": round_trip_cost_bps,
        "cost_multipliers": list(COST_MULTIPLIERS),
        "attention_delta_planted_world_net_bps_per_sample": attention_delta,
        "null_world": null,
        "planted_edge_world": planted,
        "null_random_entry_net_bps_per_sample": null["random_entry"][base_cost_key]["net_bps_per_sample"],
        "planted_full_engine_net_bps_per_sample": planted["full_attention"][base_cost_key]["net_bps_per_sample"],
        "leave_one_out_delta_vs_full": {
            feature: (
                planted[f"without_{feature}"][base_cost_key]["net_bps_per_sample"]
                - planted["full_attention"][base_cost_key]["net_bps_per_sample"]
            )
            for feature in FEATURE_NAMES
        },
        "warning": (
            "Synthetic null and planted-edge experiments validate research plumbing only. "
            "They do not establish a real-market edge or authorize live trading."
        ),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seeds", type=int, default=4)
    parser.add_argument("--steps", type=int, default=2000)
    parser.add_argument("--planted-strength", type=float, default=1.0)
    parser.add_argument("--round-trip-cost-bps", type=float, default=14.0)
    parser.add_argument("--output", type=Path, default=Path("backend/research/live_engine_ablation_report.json"))
    args = parser.parse_args()
    report = build_report(
        seeds=args.seeds,
        steps=args.steps,
        planted_strength=args.planted_strength,
        round_trip_cost_bps=args.round_trip_cost_bps,
    )
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(json.dumps({
        "output": str(args.output),
        "configuration_fingerprint": report["configuration_fingerprint"],
        "trial_count": report["trial_count"],
        "null_full_engine_net_bps_per_sample": report["null_world"]["full_attention"]["1.0"]["net_bps_per_sample"],
        "planted_full_engine_net_bps_per_sample": report["planted_full_engine_net_bps_per_sample"],
        "attention_delta_planted_world_net_bps_per_sample": report["attention_delta_planted_world_net_bps_per_sample"],
    }, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
