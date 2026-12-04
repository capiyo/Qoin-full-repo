"""Deterministic experiment orchestration over Qoin's authoritative Rust engine.

This module only schedules and records API calls. It does not implement a
second signal, portfolio, or execution simulator.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
from typing import Any

from research.backtest_client import persist_rust_experiment, run_rust_backtest, run_rust_walk_forward


def expand_experiments(config: dict[str, Any]) -> list[dict[str, Any]]:
    dataset = config.get("dataset")
    algorithms = config.get("algorithms")
    scenarios = config.get("execution_scenarios")
    if not isinstance(dataset, dict) or not isinstance(algorithms, list) or not algorithms:
        raise ValueError("config requires dataset and a non-empty algorithms list")
    if not isinstance(scenarios, list) or not scenarios:
        raise ValueError("config requires a non-empty execution_scenarios list")
    for key in ("symbol", "venue", "from_ts_ms", "to_ts_ms"):
        if key not in dataset:
            raise ValueError(f"dataset.{key} is required")
    if not str(dataset["symbol"]).strip() or not str(dataset["venue"]).strip():
        raise ValueError("dataset symbol and venue must be non-empty")
    if int(dataset["from_ts_ms"]) <= 0 or int(dataset["to_ts_ms"]) <= int(dataset["from_ts_ms"]):
        raise ValueError("dataset time range is invalid")

    runs: list[dict[str, Any]] = []
    for algorithm in algorithms:
        if not isinstance(algorithm, dict) or not str(algorithm.get("id", "")).strip():
            raise ValueError("each algorithm requires an id")
        for scenario in scenarios:
            if not isinstance(scenario, dict) or not str(scenario.get("name", "")).strip():
                raise ValueError("each execution scenario requires a name")
            payload = {
                "dataset": dataset,
                "algorithm": algorithm,
                "execution": scenario,
                "walk_forward": config.get("walk_forward"),
                "owner_uid": str(config.get("owner_uid", "research-global")),
            }
            canonical = json.dumps(payload, sort_keys=True, separators=(",", ":"), allow_nan=False)
            run_id = "qoin-exp-" + hashlib.sha256(canonical.encode("utf-8")).hexdigest()[:24]
            runs.append({
                "experiment_id": run_id,
                "dataset": dict(dataset),
                "algorithm": dict(algorithm),
                "execution": dict(scenario),
                "walk_forward": dict(config["walk_forward"]) if isinstance(config.get("walk_forward"), dict) else None,
            })
    return runs


def execute_experiments(
    config: dict[str, Any],
    *,
    output_path: str | Path,
    base_url: str | None = None,
) -> list[dict[str, Any]]:
    output = Path(output_path)
    output.parent.mkdir(parents=True, exist_ok=True)
    records: list[dict[str, Any]] = []
    runs = expand_experiments(config)
    multiple_testing_trials = len(runs)
    for run in runs:
        dataset = run["dataset"]
        algorithm = run["algorithm"]
        execution = run["execution"]
        record: dict[str, Any] = {
            "experiment_id": run["experiment_id"],
            "dataset": dataset,
            "algorithm": algorithm,
            "execution": execution,
            "engine": "qoin-rust-axum-authoritative",
            "research_only": True,
        }
        persistence_attempted = False
        try:
            result = run_rust_backtest(
                symbol=dataset["symbol"],
                venue=dataset["venue"],
                from_ts_ms=int(dataset["from_ts_ms"]),
                to_ts_ms=int(dataset["to_ts_ms"]),
                algorithm_id=algorithm["id"],
                algorithm_version=algorithm.get("version"),
                limit=int(dataset.get("limit", 50_000)),
                initial_capital=float(execution.get("initial_capital", 10_000.0)),
                fee_bps=float(execution.get("fee_bps", 10.0)),
                slippage_bps=float(execution.get("slippage_bps", 5.0)),
                latency_ms=int(execution.get("latency_ms", 0)),
                max_participation_rate=float(execution.get("max_participation_rate", 0.1)),
                market_impact_bps=float(execution.get("market_impact_bps", 5.0)),
                base_url=base_url,
            )
            record["backtest"] = result
            record["reproducibility"] = result.get("reproducibility")
            walk_forward = run["walk_forward"]
            if walk_forward:
                record["walk_forward"] = run_rust_walk_forward(
                    symbol=dataset["symbol"],
                    venue=dataset["venue"],
                    from_ts_ms=int(dataset["from_ts_ms"]),
                    to_ts_ms=int(dataset["to_ts_ms"]),
                    train_days=int(walk_forward.get("train_days", 60)),
                    test_days=int(walk_forward.get("test_days", 14)),
                    step_days=int(walk_forward.get("step_days", 14)),
                    algorithm_id=algorithm["id"],
                    algorithm_version=algorithm.get("version"),
                    limit=int(dataset.get("walk_forward_limit", 250_000)),
                    initial_capital=float(execution.get("initial_capital", 10_000.0)),
                    fee_bps=float(execution.get("fee_bps", 10.0)),
                    slippage_bps=float(execution.get("slippage_bps", 5.0)),
                    latency_ms=int(execution.get("latency_ms", 0)),
                    max_participation_rate=float(execution.get("max_participation_rate", 0.1)),
                    market_impact_bps=float(execution.get("market_impact_bps", 5.0)),
                    multiple_testing_trials=multiple_testing_trials,
                    purge_ms=int(walk_forward.get("purge_ms", 86_400_000)),
                    embargo_ms=int(walk_forward.get("embargo_ms", 86_400_000)),
                    base_url=base_url,
                )
            record["status"] = "completed"
            fingerprint_payload = json.dumps({
                "experiment_id": run["experiment_id"],
                "dataset": dataset,
                "algorithm": algorithm,
                "execution": execution,
                "reproducibility": record["reproducibility"],
                "backtest": record["backtest"],
                "walk_forward": record.get("walk_forward"),
            }, sort_keys=True, separators=(",", ":"), allow_nan=False)
            record["experiment_fingerprint"] = hashlib.sha256(
                fingerprint_payload.encode("utf-8")
            ).hexdigest()
            record["matrix_experiment_id"] = run["experiment_id"]
            record["experiment_id"] = run["experiment_id"] + "-" + record["experiment_fingerprint"][:12]
            persistence_attempted = True
            persistence = persist_rust_experiment(
                experiment_id=record["experiment_id"],
                experiment_fingerprint=record["experiment_fingerprint"],
                owner_uid=str(config.get("owner_uid", "research-global")),
                manifest={
                    "dataset": dataset,
                    "algorithm": algorithm,
                    "execution": execution,
                    "walk_forward": walk_forward,
                    "engine": "qoin-rust-axum-authoritative",
                },
                result=record,
                base_url=base_url,
            )
            record["mongodb_persistence"] = persistence
            record["persistence_status"] = "persisted"
        except Exception as error:  # record failures so a batch does not hide later results
            if persistence_attempted:
                record["status"] = "completed"
                record["persistence_status"] = "failed"
                record["mongodb_persistence_error"] = str(error)
            else:
                record["status"] = "failed"
                record["error"] = str(error)
            if not persistence_attempted:
                try:
                    failure_fingerprint_payload = json.dumps({
                        "experiment_id": run["experiment_id"],
                        "failed_record": record,
                    }, sort_keys=True, separators=(",", ":"), allow_nan=False)
                    record["experiment_fingerprint"] = hashlib.sha256(
                        failure_fingerprint_payload.encode("utf-8")
                    ).hexdigest()
                    record["matrix_experiment_id"] = run["experiment_id"]
                    record["experiment_id"] = run["experiment_id"] + "-" + record["experiment_fingerprint"][:12]
                    persistence = persist_rust_experiment(
                        experiment_id=record["experiment_id"],
                        experiment_fingerprint=record["experiment_fingerprint"],
                        owner_uid=str(config.get("owner_uid", "research-global")),
                        manifest={
                            "dataset": dataset,
                            "algorithm": algorithm,
                            "execution": execution,
                            "walk_forward": run["walk_forward"],
                            "engine": "qoin-rust-axum-authoritative",
                        },
                        result=record,
                        base_url=base_url,
                    )
                    record["mongodb_persistence"] = persistence
                    record["persistence_status"] = "persisted"
                except Exception as persistence_error:
                    record["persistence_status"] = "failed"
                    record["mongodb_persistence_error"] = str(persistence_error)
        with output.open("a", encoding="utf-8") as stream:
            stream.write(json.dumps(record, sort_keys=True, allow_nan=False) + "\n")
        records.append(record)
    return records


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", required=True, help="JSON experiment matrix")
    parser.add_argument("--output", default="qoin-experiments.jsonl")
    parser.add_argument("--base-url", default=None, help="Axum internal URL; defaults to QOIN_AXUM_INTERNAL_URL")
    args = parser.parse_args()
    config = json.loads(Path(args.config).read_text(encoding="utf-8"))
    records = execute_experiments(config, output_path=args.output, base_url=args.base_url)
    print(json.dumps({
        "runs": len(records),
        "completed": sum(record["status"] == "completed" for record in records),
        "failed": sum(record["status"] == "failed" for record in records),
        "persistence_failed": sum(record.get("persistence_status") != "persisted" for record in records),
        "output": str(args.output),
    }, sort_keys=True))
    return 0 if all(record["status"] == "completed" and record.get("persistence_status") == "persisted" for record in records) else 1


if __name__ == "__main__":
    raise SystemExit(main())
