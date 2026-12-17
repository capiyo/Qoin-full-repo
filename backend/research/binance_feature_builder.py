"""Build causal, timestamp-aligned Qoin ablation samples from Binance research files.

Features use only information timestamped at or before the decision bar close.
Targets use a later bar open/close after the configured execution delay.
"""
from __future__ import annotations

import argparse
import csv
from dataclasses import asdict
from datetime import datetime, timezone
import json
import math
from pathlib import Path
from bisect import bisect_left, bisect_right
from statistics import mean

from research.feature_ablation import Sample


def read_klines(path: Path) -> list[dict]:
    bars = []
    with path.open("r", encoding="utf-8", newline="") as stream:
        for row in csv.reader(stream):
            if not row:
                continue
            try:
                open_time = int(row[0])
                open_price = float(row[1])
                close_price = float(row[4])
                close_time = int(row[6])
                trade_count = int(row[8])
            except (ValueError, IndexError):
                continue
            if (not math.isfinite(open_price) or not math.isfinite(close_price)
                    or open_price <= 0 or close_price <= 0 or close_time < open_time
                    or trade_count < 0):
                raise ValueError(f"invalid kline row in {path}: {row}")
            bars.append({
                "open_time_ms": open_time,
                "open": open_price,
                "close": close_price,
                "close_time_ms": close_time,
                "trade_count": trade_count,
            })
    bars.sort(key=lambda row: row["open_time_ms"])
    if any(a["open_time_ms"] >= b["open_time_ms"] for a, b in zip(bars, bars[1:])):
        raise ValueError("duplicate or non-increasing kline timestamps")
    if any(b["open_time_ms"] - a["open_time_ms"] != 60_000 for a, b in zip(bars, bars[1:])):
        raise ValueError("one-minute kline history has gaps; repair or split the dataset before building samples")
    return bars


def read_jsonl(path: Path) -> list[dict]:
    if not path.exists():
        return []
    rows = []
    with path.open("r", encoding="utf-8") as stream:
        for line_number, line in enumerate(stream, 1):
            if not line.strip():
                continue
            try:
                rows.append(json.loads(line))
            except json.JSONDecodeError as exc:
                raise ValueError(f"invalid JSONL at {path}:{line_number}") from exc
    return rows


def build_samples(
    kline_path: Path,
    depth_path: Path,
    funding_path: Path,
    horizon_minutes: int = 15,
    execution_delay_minutes: int = 1,
    ofi_window_ms: int = 60_000,
    max_spread_age_ms: int = 5_000,
    ewma_alpha: float = 0.06,
    liquidation_path: Path | None = None,
) -> list[Sample]:
    if horizon_minutes < 1 or execution_delay_minutes < 0:
        raise ValueError("horizon must be positive and execution delay non-negative")
    if ofi_window_ms < 1 or max_spread_age_ms < 1 or not 0 < ewma_alpha <= 1:
        raise ValueError("feature windows and EWMA alpha are invalid")
    bars = read_klines(kline_path)
    if len(bars) <= execution_delay_minutes + horizon_minutes:
        raise ValueError("not enough kline history for the requested target horizon")

    depth = [
        row for row in read_jsonl(depth_path)
        if row.get("record_type") == "depth_update"
        and row.get("book_synced") is True
        and isinstance(row.get("metrics"), dict)
        and isinstance(row["metrics"].get("order_flow_imbalance"), (int, float))
        and math.isfinite(float(row["metrics"]["order_flow_imbalance"]))
    ]
    depth.sort(key=lambda row: int(row["event_time_ms"]))
    depth_times = [int(row["event_time_ms"]) for row in depth]

    funding = [
        row for row in read_jsonl(funding_path)
        if "fundingTime" in row and "fundingRate" in row
    ]
    funding.sort(key=lambda row: int(row["fundingTime"]))
    funding_times = [int(row["fundingTime"]) for row in funding]
    if any(not math.isfinite(float(row["fundingRate"])) for row in funding):
        raise ValueError("funding history contains a non-finite funding rate")

    liquidations = [
        row for row in (read_jsonl(liquidation_path) if liquidation_path is not None else [])
        if row.get("record_type") == "liquidation_snapshot"
        and row.get("liquidation_side") in ("long", "short")
    ]
    liquidations.sort(key=lambda row: int(row["event_time_ms"]))
    liquidation_times = [int(row["event_time_ms"]) for row in liquidations]

    samples: list[Sample] = []
    ewma_abs_return = 0.0
    for index, bar in enumerate(bars):
        if index > 0:
            previous_close = bars[index - 1]["close"]
            one_minute_return = abs(bar["close"] / previous_close - 1.0)
            ewma_abs_return = ewma_alpha * one_minute_return + (1.0 - ewma_alpha) * ewma_abs_return

        entry_index = index + 1 + execution_delay_minutes
        exit_index = entry_index + horizon_minutes - 1
        if exit_index >= len(bars):
            break

        decision_time = int(bar["close_time_ms"])
        depth_end = bisect_right(depth_times, decision_time)
        depth_start = bisect_left(depth_times, decision_time - ofi_window_ms)
        window = depth[depth_start:depth_end]
        ofi = mean(float(row["metrics"]["order_flow_imbalance"]) for row in window) if window else 0.0

        latest_depth_index = depth_end - 1
        spread_bps = None
        if latest_depth_index >= 0:
            latest_depth = depth[latest_depth_index]
            age = decision_time - int(latest_depth["event_time_ms"])
            candidate = latest_depth["metrics"].get("spread_bps")
            if 0 <= age <= max_spread_age_ms and isinstance(candidate, (int, float)):
                candidate = float(candidate)
                if not math.isfinite(candidate) or candidate < 0:
                    raise ValueError("depth history contains an invalid spread")
                spread_bps = candidate

        funding_index = bisect_right(funding_times, decision_time) - 1
        funding_rate = float(funding[funding_index]["fundingRate"]) if funding_index >= 0 else None

        liquidation_end = bisect_right(liquidation_times, decision_time)
        liquidation_start = bisect_left(liquidation_times, decision_time - ofi_window_ms)
        liquidation_rows = liquidations[liquidation_start:liquidation_end]
        unique_liquidations = {}
        for liquidation in liquidation_rows:
            order_id = str(liquidation.get("order_id") or (
                f"{liquidation.get('trade_time_ms')}:{liquidation.get('exchange_side')}:{liquidation.get('price')}"
            ))
            unique_liquidations[order_id] = liquidation
        liquidation_window = sorted(
            unique_liquidations.values(), key=lambda row: int(row["event_time_ms"])
        )
        liquidation_events = len(liquidation_window)
        last_liquidation_side = (
            liquidation_window[-1]["liquidation_side"] if liquidation_window else None
        )

        entry_price = bars[entry_index]["open"]
        exit_price = bars[exit_index]["close"]
        future_return_bps = (exit_price / entry_price - 1.0) * 10_000.0
        samples.append(Sample(
            order_flow_imbalance=max(-1.0, min(1.0, ofi)),
            funding_rate=funding_rate,
            spread_bps=spread_bps,
            ewma_abs_return=ewma_abs_return,
            event_intensity=math.log1p(max(0, int(bar["trade_count"]))),
            liquidation_events=liquidation_events,
            last_liquidation_side=last_liquidation_side,
            future_return_bps=future_return_bps,
            timestamp_ms=decision_time,
            target_horizon_minutes=horizon_minutes,
            execution_delay_minutes=execution_delay_minutes,
        ))
    return samples


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive-root", type=Path, default=Path("data/binance_um"))
    parser.add_argument("--depth-root", type=Path, default=Path("data/binance_um_live"))
    parser.add_argument("--symbol", default="BTCUSDT")
    parser.add_argument("--horizon-minutes", type=int, default=15)
    parser.add_argument("--execution-delay-minutes", type=int, default=1)
    parser.add_argument("--output", type=Path, default=Path("data/qoin_samples.jsonl"))
    args = parser.parse_args()
    symbol = args.symbol.upper()
    archive_dir = args.archive_root / symbol
    depth_path = args.depth_root / symbol / "depth.jsonl"
    liquidation_path = args.depth_root / symbol / "liquidations.jsonl"
    samples = build_samples(
        archive_dir / "klines_1m.csv",
        depth_path,
        archive_dir / "funding_rate.jsonl",
        horizon_minutes=args.horizon_minutes,
        execution_delay_minutes=args.execution_delay_minutes,
        liquidation_path=liquidation_path,
    )
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.output.open("w", encoding="utf-8") as stream:
        for sample in samples:
            stream.write(json.dumps(asdict(sample), sort_keys=True) + "\n")
    summary = {
        "symbol": symbol,
        "sample_count": len(samples),
        "first_decision_time_ms": samples[0].timestamp_ms if samples else None,
        "last_decision_time_ms": samples[-1].timestamp_ms if samples else None,
        "missing_spread_samples": sum(sample.spread_bps is None for sample in samples),
        "missing_funding_samples": sum(sample.funding_rate is None for sample in samples),
        "liquidation_feature_status": (
            "force-order snapshots included; snapshot stream may be incomplete"
            if liquidation_path.exists() else "unavailable; no force-order capture file"
        ),
        "target_horizon_minutes": args.horizon_minutes,
        "execution_delay_minutes": args.execution_delay_minutes,
        "output": str(args.output),
        "causal_alignment": True,
    }
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
