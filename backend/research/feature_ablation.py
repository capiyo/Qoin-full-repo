"""Exhaustive, paired feature-ablation research for Qoin's Python reference model.

This module is research-only. It never connects to an exchange or submits orders.
Synthetic outcomes validate experimental plumbing, not real-market profitability.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass, replace
from itertools import combinations
import json
import math
import random
from pathlib import Path
from statistics import mean, stdev
from typing import Iterable

from research.replay import deflated_sharpe_ratio, walk_forward_splits
from research.vector_model import FEATURE_NAMES, decide


@dataclass(frozen=True)
class Sample:
    order_flow_imbalance: float
    funding_rate: float | None
    spread_bps: float | None
    ewma_abs_return: float
    event_intensity: float
    liquidation_events: int
    last_liquidation_side: str | None
    future_return_bps: float
    timestamp_ms: int = 0
    target_horizon_minutes: int = 1
    execution_delay_minutes: int = 0


@dataclass(frozen=True)
class AblationResult:
    enabled_features: tuple[str, ...]
    feature_count: int
    sample_count: int
    trades: int
    coverage: float
    gross_bps_per_trade: float
    net_bps_per_trade: float
    gross_bps_per_sample: float
    net_bps_per_sample: float
    win_rate: float
    t_stat: float | None
    action_counts: dict[str, int]
    sample_returns: tuple[float, ...] = ()


def load_samples_jsonl(path: Path) -> list[Sample]:
    """Load builder output and reject malformed, non-finite or unordered samples."""
    samples = []
    with path.open("r", encoding="utf-8") as stream:
        for line_number, line in enumerate(stream, 1):
            if not line.strip():
                continue
            try:
                payload = json.loads(line)
                payload["order_flow_imbalance"] = float(payload["order_flow_imbalance"])
                payload["ewma_abs_return"] = float(payload["ewma_abs_return"])
                payload["event_intensity"] = float(payload["event_intensity"])
                payload["future_return_bps"] = float(payload["future_return_bps"])
                payload["funding_rate"] = (None if payload.get("funding_rate") is None
                                           else float(payload["funding_rate"]))
                payload["spread_bps"] = (None if payload.get("spread_bps") is None
                                         else float(payload["spread_bps"]))
                payload["liquidation_events"] = int(payload["liquidation_events"])
                payload["timestamp_ms"] = int(payload["timestamp_ms"])
                payload["target_horizon_minutes"] = int(payload.get("target_horizon_minutes", 1))
                payload["execution_delay_minutes"] = int(payload.get("execution_delay_minutes", 0))
                sample = Sample(**payload)
            except (json.JSONDecodeError, TypeError, KeyError, ValueError) as exc:
                raise ValueError(f"invalid sample at {path}:{line_number}") from exc
            values = (sample.order_flow_imbalance, sample.ewma_abs_return,
                      sample.event_intensity, sample.future_return_bps)
            if any(not math.isfinite(value) for value in values):
                raise ValueError(f"non-finite sample value at {path}:{line_number}")
            if sample.event_intensity < 0 or sample.ewma_abs_return < 0:
                raise ValueError(f"negative non-negative feature at {path}:{line_number}")
            if sample.funding_rate is not None and not math.isfinite(sample.funding_rate):
                raise ValueError(f"invalid funding rate at {path}:{line_number}")
            if sample.spread_bps is not None and (
                not math.isfinite(sample.spread_bps) or sample.spread_bps < 0
            ):
                raise ValueError(f"invalid spread at {path}:{line_number}")
            if sample.liquidation_events < 0 or sample.last_liquidation_side not in (None, "long", "short"):
                raise ValueError(f"invalid liquidation fields at {path}:{line_number}")
            if sample.timestamp_ms <= 0:
                raise ValueError(f"missing decision timestamp at {path}:{line_number}")
            if sample.target_horizon_minutes < 1 or sample.execution_delay_minutes < 0:
                raise ValueError(f"invalid label horizon metadata at {path}:{line_number}")
            if samples and sample.timestamp_ms <= samples[-1].timestamp_ms:
                raise ValueError("sample timestamps must be strictly increasing")
            samples.append(sample)
    if not samples:
        raise ValueError("sample file is empty")
    return samples


def build_dataset_report(samples: Iterable[Sample], round_trip_cost_bps: float = 14.0) -> dict:
    """Run the same diagnostics on a chronological recorded-data sample set."""
    rows = list(samples)
    if len(rows) < 30:
        raise ValueError("at least 30 chronological samples are required for walk-forward analysis")
    if any(row.timestamp_ms <= 0 for row in rows) or any(
        right.timestamp_ms - left.timestamp_ms != 60_000 for left, right in zip(rows, rows[1:])
    ):
        raise ValueError("recorded samples must have contiguous one-minute timestamps")
    grid = exhaustive_ablation(rows, round_trip_cost_bps)
    ranked = sorted(grid, key=lambda result: (-result.net_bps_per_sample, result.feature_count, result.enabled_features))
    attention = evaluate(rows, FEATURE_NAMES, round_trip_cost_bps, attention=True)
    no_attention = evaluate(rows, FEATURE_NAMES, round_trip_cost_bps, attention=False)
    train_size, test_size = max(10, len(rows) // 3), max(5, len(rows) // 6)
    label_gap = rows[0].target_horizon_minutes + rows[0].execution_delay_minutes
    walk_forward = walk_forward_feature_selection(
        rows, train_size, test_size, purge=label_gap, embargo=2,
        round_trip_cost_bps=round_trip_cost_bps,
    )
    return {
        "schema_version": 1,
        "experiment": "qoin_recorded_data_feature_ablation",
        "research_only": True,
        "synthetic_data_only": False,
        "sample_count": len(rows),
        "first_decision_time_ms": rows[0].timestamp_ms,
        "last_decision_time_ms": rows[-1].timestamp_ms,
        "round_trip_cost_bps": round_trip_cost_bps,
        "subset_count": len(grid),
        "best_subset_in_full_sample_descriptive_only": {
            "features": list(ranked[0].enabled_features),
            "net_bps_per_sample": ranked[0].net_bps_per_sample,
            "trades": ranked[0].trades,
        },
        "full_model": {
            "net_bps_per_sample": attention.net_bps_per_sample,
            "trades": attention.trades,
            "coverage": attention.coverage,
        },
        "attention_delta_bps_per_sample": attention.net_bps_per_sample - no_attention.net_bps_per_sample,
        "attention_comparison": {
            "mean_attention_delta_bps_per_sample": attention.net_bps_per_sample - no_attention.net_bps_per_sample,
            "with_attention_net_bps_per_sample": attention.net_bps_per_sample,
            "without_attention_net_bps_per_sample": no_attention.net_bps_per_sample,
        },
        "cost_stress": cost_stress_report(rows, round_trip_cost_bps),
        "feature_importance": feature_importance_report(rows, round_trip_cost_bps),
        "pairwise_interactions": pairwise_interactions(rows, round_trip_cost_bps),
        "permutation_controls": permutation_controls(rows, FEATURE_NAMES, round_trip_cost_bps),
        "walk_forward": walk_forward,
        "rows": [
            {
                "features": list(result.enabled_features),
                "enabled_features": list(result.enabled_features),
                "feature_count": result.feature_count,
                "trades": result.trades,
                "coverage": result.coverage,
                "gross_bps_per_trade": result.gross_bps_per_trade,
                "net_bps_per_trade": result.net_bps_per_trade,
                "mean_net_bps_per_trade": result.net_bps_per_trade,
                "net_bps_per_sample": result.net_bps_per_sample,
                "mean_net_bps_per_sample": result.net_bps_per_sample,
                "win_rate": result.win_rate,
            } for result in grid
        ],
        "warning": "Recorded historical results remain backtests; they do not establish future or live profitability.",
    }

def _validate_features(features: Iterable[str]) -> tuple[str, ...]:
    selected = tuple(sorted(set(features)))
    unknown = set(selected) - set(FEATURE_NAMES)
    if unknown:
        raise ValueError(f"unknown feature names: {sorted(unknown)}")
    return selected


def generate_samples(seed: int = 7, steps: int = 4000,
                     planted_edge: float = 0.0) -> list[Sample]:
    """Generate reproducible samples with a known, explicitly synthetic linear edge."""
    if steps < 2 or not math.isfinite(planted_edge) or planted_edge < 0:
        raise ValueError("steps must be >= 2 and planted_edge must be finite and non-negative")
    rng = random.Random(seed)
    samples: list[Sample] = []
    # Coefficients mirror the directional signs in vector_model; the target is
    # intentionally simple so the positive control has a known answer.
    weights = (0.70, -0.15, -0.10, -0.08, 0.0, 0.10)
    for _ in range(steps):
        ofi = rng.uniform(-1.0, 1.0)
        funding = rng.uniform(-0.01, 0.01) if rng.random() > 0.08 else None
        spread = rng.uniform(0.1, 20.0) if rng.random() > 0.03 else None
        ewma = rng.uniform(0.0, 0.03)
        intensity = rng.uniform(0.1, 15.0)
        liquidation_events = rng.randint(0, 12)
        liquidation_side = rng.choice((None, "long", "short"))
        spread_feature = min(max(spread if spread is not None else 100.0, 0.0), 500.0) / 500.0
        values = (
            max(-1.0, min(1.0, ofi)),
            max(-1.0, min(1.0, (funding or 0.0) * 100.0)),
            max(0.0, min(1.0, spread_feature)),
            max(0.0, min(1.0, ewma / 0.01)),
            max(0.0, min(1.0, intensity / 10.0)),
            max(-1.0, min(1.0, liquidation_events / 10.0))
            * (-1.0 if liquidation_side == "long" else 1.0 if liquidation_side == "short" else 0.0),
        )
        latent_edge = sum(w * x for w, x in zip(weights, values))
        future_return = planted_edge * 30.0 * latent_edge + rng.gauss(0.0, 8.0)
        samples.append(Sample(ofi, funding, spread, ewma, intensity,
                              liquidation_events, liquidation_side, future_return))
    return samples


def decide_ablation(sample: Sample, enabled_features: Iterable[str]) -> dict:
    """Run the reference model with selected feature contributions neutralized.

    Spread and event-intensity eligibility gates remain independently satisfied
    when their *feature contribution* is ablated. This isolates feature value
    from the model's separate safety gates.
    """
    enabled = set(_validate_features(enabled_features))
    return decide(
        sample.order_flow_imbalance if "order_flow_imbalance" in enabled else 0.0,
        sample.funding_rate if "funding_pressure" in enabled else 0.0,
        sample.spread_bps if "liquidity_stress" in enabled else (None if sample.spread_bps is None else 0.0),
        sample.ewma_abs_return if "volatility_shock" in enabled else 0.0,
        sample.event_intensity if "event_intensity" in enabled else 1e-12,
        sample.liquidation_events if "liquidation_pressure" in enabled else 0,
        sample.last_liquidation_side if "liquidation_pressure" in enabled else None,
    )


def decide_without_attention(sample: Sample, enabled_features: Iterable[str]) -> dict:
    """Evaluate the same normalized features and gates without the attention transform."""
    enabled = set(_validate_features(enabled_features))
    spread = sample.spread_bps if "liquidity_stress" in enabled else (
        None if sample.spread_bps is None else 0.0
    )
    intensity = sample.event_intensity if "event_intensity" in enabled else 1e-12
    result = decide(
        sample.order_flow_imbalance if "order_flow_imbalance" in enabled else 0.0,
        sample.funding_rate if "funding_pressure" in enabled else 0.0,
        spread,
        sample.ewma_abs_return if "volatility_shock" in enabled else 0.0,
        intensity,
        sample.liquidation_events if "liquidation_pressure" in enabled else 0,
        sample.last_liquidation_side if "liquidation_pressure" in enabled else None,
    )
    features = result["features"]
    bullish = max(0.0, .70 * features[0] - .15 * features[1] - .10 * features[2]
                  - .08 * features[3] + .10 * features[5])
    bearish = max(0.0, -.70 * features[0] + .15 * features[1] - .10 * features[2]
                  - .08 * features[3] - .10 * features[5])
    magnitude = math.hypot(bullish, bearish)
    angle = math.atan2(bearish, bullish)
    buy_angle, sell_angle = angle, math.pi / 2 - angle
    threshold = result["angular_threshold_radians"]
    if spread is None or spread > 25:
        action, reason = "wait", "spread missing or above the conservative 25 bps baseline gate"
    elif intensity <= 0:
        action, reason = "wait", "no recent event-intensity evidence"
    elif magnitude < result["magnitude_threshold"]:
        action, reason = "wait", "decision-vector magnitude below threshold"
    elif buy_angle <= threshold and bullish > bearish:
        action, reason = "buy", "vector lies inside buy angular boundary and passes magnitude/liquidity gates"
    elif sell_angle <= threshold and bearish > bullish:
        action, reason = "sell", "vector lies inside sell angular boundary and passes magnitude/liquidity gates"
    else:
        action, reason = "wait", "vector direction is outside both angular decision boundaries"
    result.update({
        "attention": [],
        "attended_features": features,
        "decision_vector": [bullish, bearish],
        "magnitude": magnitude,
        "angle_radians": angle,
        "buy_angle_radians": buy_angle,
        "sell_angle_radians": sell_angle,
        "action": action,
        "reason": reason,
    })
    return result

def evaluate(samples: Iterable[Sample], enabled_features: Iterable[str],
             round_trip_cost_bps: float = 14.0, attention: bool = True,
             include_returns: bool = False) -> AblationResult:
    """Evaluate one feature subset on identical samples and a fixed cost assumption."""
    rows = list(samples)
    if not rows:
        raise ValueError("samples cannot be empty")
    if not math.isfinite(round_trip_cost_bps) or round_trip_cost_bps < 0:
        raise ValueError("round_trip_cost_bps must be finite and non-negative")
    enabled = _validate_features(enabled_features)
    counts = {"buy": 0, "sell": 0, "wait": 0}
    trade_returns: list[float] = []
    sample_returns: list[float] = []
    for sample in rows:
        decision = (decide_ablation(sample, enabled) if attention
                    else decide_without_attention(sample, enabled))
        action = decision["action"]
        counts[action] += 1
        if action == "buy":
            net_return = sample.future_return_bps - round_trip_cost_bps
            trade_returns.append(net_return)
            if include_returns:
                sample_returns.append(net_return)
        elif action == "sell":
            net_return = -sample.future_return_bps - round_trip_cost_bps
            trade_returns.append(net_return)
            if include_returns:
                sample_returns.append(net_return)
        elif include_returns:
            sample_returns.append(0.0)
    gross = [value + round_trip_cost_bps for value in trade_returns]
    net_mean = mean(trade_returns) if trade_returns else 0.0
    gross_mean = mean(gross) if gross else 0.0
    t_stat = None
    if len(trade_returns) >= 2:
        deviation = stdev(trade_returns)
        if deviation > 0:
            t_stat = net_mean / (deviation / math.sqrt(len(trade_returns)))
    return AblationResult(
        enabled_features=enabled,
        feature_count=len(enabled),
        sample_count=len(rows),
        trades=len(trade_returns),
        coverage=len(trade_returns) / len(rows),
        gross_bps_per_trade=gross_mean,
        net_bps_per_trade=net_mean,
        gross_bps_per_sample=sum(gross) / len(rows),
        net_bps_per_sample=sum(trade_returns) / len(rows),
        win_rate=sum(value > 0 for value in trade_returns) / len(trade_returns) if trade_returns else 0.0,
        t_stat=t_stat,
        action_counts=counts,
        sample_returns=tuple(sample_returns),
    )


def exhaustive_ablation(samples: Iterable[Sample],
                        round_trip_cost_bps: float = 14.0) -> list[AblationResult]:
    """Evaluate all 2^6 feature subsets, including the empty and full models."""
    rows = list(samples)
    results = []
    names = tuple(FEATURE_NAMES)
    for size in range(len(names) + 1):
        for subset in combinations(names, size):
            results.append(evaluate(rows, subset, round_trip_cost_bps))
    return results


def permute_feature(samples: Iterable[Sample], feature: str, seed: int) -> list[Sample]:
    """Shuffle one feature across rows while keeping targets and gate eligibility paired."""
    rows = list(samples)
    if feature not in FEATURE_NAMES:
        raise ValueError(f"unknown feature: {feature}")
    rng = random.Random(seed)
    if feature == "liquidity_stress":
        # Preserve missing-spread locations so this tests feature contribution,
        # not the independent missing-spread abstention gate.
        indices = [i for i, row in enumerate(rows) if row.spread_bps is not None]
        values = [rows[i].spread_bps for i in indices]
        rng.shuffle(values)
        for index, value in zip(indices, values):
            rows[index] = replace(rows[index], spread_bps=value)
    elif feature == "liquidation_pressure":
        values = [(row.liquidation_events, row.last_liquidation_side) for row in rows]
        rng.shuffle(values)
        rows = [replace(row, liquidation_events=value[0], last_liquidation_side=value[1])
                for row, value in zip(rows, values)]
    else:
        attr = {
            "order_flow_imbalance": "order_flow_imbalance",
            "funding_pressure": "funding_rate",
            "volatility_shock": "ewma_abs_return",
            "event_intensity": "event_intensity",
        }[feature]
        values = [getattr(row, attr) for row in rows]
        rng.shuffle(values)
        rows = [replace(row, **{attr: value}) for row, value in zip(rows, values)]
    return rows


def permutation_controls(samples: Iterable[Sample], enabled_features: Iterable[str] = FEATURE_NAMES,
                         round_trip_cost_bps: float = 14.0, seed: int = 101) -> list[dict]:
    """Compare intact features with one-at-a-time shuffled controls on identical targets."""
    rows = list(samples)
    enabled = _validate_features(enabled_features)
    original = evaluate(rows, enabled, round_trip_cost_bps)
    controls = []
    for index, feature in enumerate(enabled):
        shuffled = permute_feature(rows, feature, seed + index)
        result = evaluate(shuffled, enabled, round_trip_cost_bps)
        controls.append({
            "permuted_feature": feature,
            "original_net_bps_per_sample": original.net_bps_per_sample,
            "permuted_net_bps_per_sample": result.net_bps_per_sample,
            "net_per_sample_delta": original.net_bps_per_sample - result.net_bps_per_sample,
            "original_trades": original.trades,
            "permuted_trades": result.trades,
        })
    return controls


def pairwise_interactions(samples: Iterable[Sample], round_trip_cost_bps: float = 14.0) -> list[dict]:
    """Estimate descriptive two-feature synergy using net return per input sample."""
    rows = list(samples)
    empty = evaluate(rows, (), round_trip_cost_bps).net_bps_per_sample
    singles = {name: evaluate(rows, (name,), round_trip_cost_bps).net_bps_per_sample
               for name in FEATURE_NAMES}
    results = []
    for left, right in combinations(FEATURE_NAMES, 2):
        pair = evaluate(rows, (left, right), round_trip_cost_bps).net_bps_per_sample
        synergy = pair - singles[left] - singles[right] + empty
        results.append({
            "feature_a": left, "feature_b": right,
            "empty_baseline_net_bps_per_sample": empty,
            "feature_a_net_bps_per_sample": singles[left],
            "feature_b_net_bps_per_sample": singles[right],
            "pair_net_bps_per_sample": pair,
            "synergy_net_bps_per_sample": synergy,
        })
    return results

def feature_importance_report(samples: Iterable[Sample], round_trip_cost_bps: float = 14.0) -> dict:
    """Return paired leave-one-feature-out and single-feature net-per-sample deltas."""
    rows = list(samples)
    full = evaluate(rows, FEATURE_NAMES, round_trip_cost_bps)
    empty = evaluate(rows, (), round_trip_cost_bps)
    leave_one_out = []
    single_feature = []
    for feature in FEATURE_NAMES:
        without = tuple(name for name in FEATURE_NAMES if name != feature)
        reduced = evaluate(rows, without, round_trip_cost_bps)
        single = evaluate(rows, (feature,), round_trip_cost_bps)
        leave_one_out.append({
            "feature_removed": feature,
            "full_net_bps_per_sample": full.net_bps_per_sample,
            "without_feature_net_bps_per_sample": reduced.net_bps_per_sample,
            "contribution_delta_bps_per_sample": full.net_bps_per_sample - reduced.net_bps_per_sample,
            "full_trades": full.trades,
            "without_feature_trades": reduced.trades,
        })
        single_feature.append({
            "feature": feature,
            "empty_baseline_net_bps_per_sample": empty.net_bps_per_sample,
            "single_feature_net_bps_per_sample": single.net_bps_per_sample,
            "single_feature_delta_bps_per_sample": single.net_bps_per_sample - empty.net_bps_per_sample,
            "trades": single.trades,
        })
    return {
        "full_model_net_bps_per_sample": full.net_bps_per_sample,
        "empty_model_net_bps_per_sample": empty.net_bps_per_sample,
        "leave_one_out": leave_one_out,
        "single_feature": single_feature,
    }

def walk_forward_feature_selection(
    samples: Iterable[Sample], train_size: int, test_size: int, purge: int, embargo: int,
    round_trip_cost_bps: float = 14.0,
) -> dict:
    """Select among all 64 masks on train only; score selected masks on later test folds."""
    rows = list(samples)
    if not rows:
        raise ValueError("samples cannot be empty")
    label_configs = {
        (row.target_horizon_minutes, row.execution_delay_minutes) for row in rows
    }
    if len(label_configs) != 1:
        raise ValueError("all samples in a walk-forward run must use the same target horizon and delay")
    target_horizon, execution_delay = next(iter(label_configs))
    required_gap = target_horizon + execution_delay
    if purge + embargo < required_gap:
        raise ValueError(
            f"purge + embargo ({purge + embargo}) must cover the forward-label span ({required_gap})"
        )
    splits = walk_forward_splits(len(rows), train_size, test_size, purge, embargo)
    if not splits:
        raise ValueError("not enough samples for a purged/embargoed walk-forward split")
    folds = []
    out_of_sample_returns: list[float] = []
    for fold_index, (train_range, test_range) in enumerate(splits):
        train_rows = [rows[index] for index in train_range]
        test_rows = [rows[index] for index in test_range]
        candidates = exhaustive_ablation(train_rows, round_trip_cost_bps)
        selected = sorted(
            candidates,
            key=lambda result: (-result.net_bps_per_sample, result.feature_count, result.enabled_features),
        )[0]
        selected_test = evaluate(test_rows, selected.enabled_features, round_trip_cost_bps, include_returns=True)
        out_of_sample_returns.extend(selected_test.sample_returns)
        full_test = evaluate(test_rows, FEATURE_NAMES, round_trip_cost_bps)
        no_attention_test = evaluate(test_rows, FEATURE_NAMES, round_trip_cost_bps, attention=False)
        folds.append({
            "fold": fold_index,
            "train_start_index": train_range.start,
            "train_end_index_exclusive": train_range.stop,
            "test_start_index": test_range.start,
            "test_end_index_exclusive": test_range.stop,
            "purge": purge,
            "embargo": embargo,
            "selected_features": list(selected.enabled_features),
            "selected_feature_count": selected.feature_count,
            "train_net_bps_per_sample": selected.net_bps_per_sample,
            "selected_test_net_bps_per_sample": selected_test.net_bps_per_sample,
            "selected_test_net_bps_per_trade": selected_test.net_bps_per_trade,
            "selected_test_trades": selected_test.trades,
            "selected_test_coverage": selected_test.coverage,
            "full_model_test_net_bps_per_sample": full_test.net_bps_per_sample,
            "no_attention_test_net_bps_per_sample": no_attention_test.net_bps_per_sample,
            "selected_on_train_only": True,
        })
    test_returns = [fold["selected_test_net_bps_per_sample"] for fold in folds]
    dsr_returns = out_of_sample_returns[::required_gap]
    return {
        "selection_method": "best training net bps per sample; ties prefer fewer features then lexical order",
        "selection_trials_per_fold": 64,
        "purge": purge,
        "embargo": embargo,
        "fold_count": len(folds),
        "mean_selected_test_net_bps_per_sample": mean(test_returns),
        "positive_test_fold_fraction": sum(value > 0 for value in test_returns) / len(test_returns),
        "deflated_sharpe_ratio_trials_64": deflated_sharpe_ratio(dsr_returns, trials=64),
        "out_of_sample_sample_count": len(out_of_sample_returns),
        "dsr_observation_count": len(dsr_returns),
        "dsr_non_overlapping_stride_samples": required_gap,
        "folds": folds,
        "warning": "Synthetic walk-forward results validate selection mechanics only; not market edge.",
    }

def cost_stress_report(samples: Iterable[Sample], base_cost_bps: float = 14.0) -> list[dict]:
    """Stress fixed round-trip costs without changing signals or sample selection."""
    rows = list(samples)
    strategies = {
        "full_model": FEATURE_NAMES,
        "ofi_only": ("order_flow_imbalance",),
    }
    report = []
    for strategy_name, features in strategies.items():
        for multiplier in (1.0, 1.5, 2.0):
            cost = base_cost_bps * multiplier
            result = evaluate(rows, features, cost)
            report.append({
                "strategy": strategy_name,
                "cost_multiplier": multiplier,
                "round_trip_cost_bps": cost,
                "trades": result.trades,
                "coverage": result.coverage,
                "gross_bps_per_trade": result.gross_bps_per_trade,
                "net_bps_per_trade": result.net_bps_per_trade,
                "net_bps_per_sample": result.net_bps_per_sample,
            })
    return report

def build_report(seeds: int = 12, steps: int = 4000,
                 planted_edge: float = 0.0,
                 round_trip_cost_bps: float = 14.0) -> dict:
    """Aggregate paired runs over seeds; every subset sees the same seed samples."""
    if seeds < 2:
        raise ValueError("seeds must be >= 2")
    if steps < 6:
        raise ValueError("steps must be >= 6 for purged walk-forward validation")
    by_subset: dict[tuple[str, ...], list[AblationResult]] = {}
    for seed in range(seeds):
        samples = generate_samples(seed=seed + 1, steps=steps, planted_edge=planted_edge)
        for result in exhaustive_ablation(samples, round_trip_cost_bps):
            by_subset.setdefault(result.enabled_features, []).append(result)
    rows = []
    for subset, results in sorted(by_subset.items(), key=lambda item: (len(item[0]), item[0])):
        rows.append({
            "enabled_features": list(subset),
            "feature_count": len(subset),
            "seeds": seeds,
            "steps_per_seed": steps,
            "mean_trades": mean(r.trades for r in results),
            "mean_coverage": mean(r.coverage for r in results),
            "mean_gross_bps_per_trade": mean(r.gross_bps_per_trade for r in results),
            "mean_net_bps_per_trade": mean(r.net_bps_per_trade for r in results),
            "mean_gross_bps_per_sample": mean(r.gross_bps_per_sample for r in results),
            "mean_net_bps_per_sample": mean(r.net_bps_per_sample for r in results),
            "positive_seed_fraction": sum(r.net_bps_per_sample > 0 for r in results) / seeds,
            "mean_win_rate": mean(r.win_rate for r in results),
            "mean_t_stat": mean(r.t_stat for r in results if r.t_stat is not None)
                if any(r.t_stat is not None for r in results) else None,
        })
    wf_samples = generate_samples(seed=1, steps=steps, planted_edge=planted_edge)
    wf_train_size = max(10, steps // 3)
    wf_test_size = max(5, steps // 6)
    walk_forward_report = walk_forward_feature_selection(
        wf_samples, wf_train_size, wf_test_size, purge=2, embargo=2,
        round_trip_cost_bps=round_trip_cost_bps,
    )
    attention_rows = []
    for seed in range(seeds):
        paired_samples = generate_samples(seed=seed + 1, steps=steps, planted_edge=planted_edge)
        with_attention = evaluate(paired_samples, FEATURE_NAMES, round_trip_cost_bps, attention=True)
        without_attention = evaluate(paired_samples, FEATURE_NAMES, round_trip_cost_bps, attention=False)
        attention_rows.append({
            "seed": seed + 1,
            "with_attention_net_bps_per_sample": with_attention.net_bps_per_sample,
            "without_attention_net_bps_per_sample": without_attention.net_bps_per_sample,
            "attention_delta_bps_per_sample": (
                with_attention.net_bps_per_sample - without_attention.net_bps_per_sample
            ),
            "with_attention_trades": with_attention.trades,
            "without_attention_trades": without_attention.trades,
        })
    attention_comparison = {
        "seeds": seeds,
        "mean_with_attention_net_bps_per_sample": mean(
            row["with_attention_net_bps_per_sample"] for row in attention_rows
        ),
        "mean_without_attention_net_bps_per_sample": mean(
            row["without_attention_net_bps_per_sample"] for row in attention_rows
        ),
        "mean_attention_delta_bps_per_sample": mean(
            row["attention_delta_bps_per_sample"] for row in attention_rows
        ),
        "rows": attention_rows,
    }
    return {
        "schema_version": 1,
        "experiment": "qoin_exhaustive_feature_ablation",
        "research_only": True,
        "synthetic_data_only": True,
        "planted_edge": planted_edge,
        "round_trip_cost_bps": round_trip_cost_bps,
        "seeds": seeds,
        "steps_per_seed": steps,
        "feature_names": list(FEATURE_NAMES),
        "subset_count": len(rows),
        "interpretation_warning": (
            "Synthetic results validate the harness only. They do not establish "
            "predictive edge or profitability on recorded market data."
        ),
        "rows": rows,
        "attention_comparison": attention_comparison,
        "cost_stress": cost_stress_report(
            generate_samples(seed=1, steps=steps, planted_edge=planted_edge),
            round_trip_cost_bps,
        ),
        "walk_forward": walk_forward_report,
        "feature_importance": feature_importance_report(
            generate_samples(seed=1, steps=steps, planted_edge=planted_edge),
            round_trip_cost_bps,
        ),
        "pairwise_interactions": pairwise_interactions(
            generate_samples(seed=1, steps=steps, planted_edge=planted_edge),
            round_trip_cost_bps,
        ),
        "permutation_controls": permutation_controls(
            generate_samples(seed=1, steps=steps, planted_edge=planted_edge),
            FEATURE_NAMES, round_trip_cost_bps, seed=991,
        ),
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, default=None, help="chronological Sample JSONL from binance_feature_builder")
    parser.add_argument("--seeds", type=int, default=12)
    parser.add_argument("--steps", type=int, default=4000)
    parser.add_argument("--edge", type=float, default=0.0)
    parser.add_argument("--cost-bps", type=float, default=14.0)
    parser.add_argument("--output", type=Path, default=Path("feature_ablation_report.json"))
    args = parser.parse_args()
    report = (
        build_dataset_report(load_samples_jsonl(args.input), args.cost_bps)
        if args.input is not None
        else build_report(args.seeds, args.steps, args.edge, args.cost_bps)
    )
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({
        "output": str(args.output),
        "subsets": report["subset_count"],
        "seeds": report.get("seeds"),
        "steps_per_seed": report.get("steps_per_seed"),
        "sample_count": report.get("sample_count"),
        "best_net_subset": max(report["rows"], key=lambda row: row["mean_net_bps_per_sample"]),
        "full_model": next(row for row in report["rows"] if row["feature_count"] == len(FEATURE_NAMES)
                           and len(row["enabled_features"]) == len(FEATURE_NAMES)),
        "attention_delta_bps_per_sample": report["attention_comparison"]["mean_attention_delta_bps_per_sample"],
        "walk_forward": {
            "fold_count": report["walk_forward"]["fold_count"],
            "mean_selected_test_net_bps_per_sample": report["walk_forward"]["mean_selected_test_net_bps_per_sample"],
            "positive_test_fold_fraction": report["walk_forward"]["positive_test_fold_fraction"],
            "deflated_sharpe_ratio_trials_64": report["walk_forward"]["deflated_sharpe_ratio_trials_64"],
            "dsr_observation_count": report["walk_forward"]["dsr_observation_count"],
            "dsr_non_overlapping_stride_samples": report["walk_forward"]["dsr_non_overlapping_stride_samples"],
        },
        "feature_importance": report["feature_importance"],
        "cost_stress": report["cost_stress"],
        "permutation_controls": report["permutation_controls"],
    }, indent=2))


if __name__ == "__main__":
    main()
