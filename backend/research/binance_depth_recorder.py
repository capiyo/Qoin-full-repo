"""Prospective Binance USD-M L2 recorder with snapshot/diff sequence validation.

Research-only. It records market data and never sends trading or account requests.
Install backend/research-requirements.txt before running.
"""
from __future__ import annotations

import argparse
import asyncio
from datetime import datetime, timezone
import json
import time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import Request, urlopen


REST_ROOT = "https://fapi.binance.com"
WS_ROOT = "wss://fstream.binance.com/ws"
USER_AGENT = "QoinResearchDepthRecorder/1.0"


def initial_event_bridges(snapshot_id: int, event: dict) -> bool:
    return int(event["U"]) <= snapshot_id <= int(event["u"])


def event_is_contiguous(previous_update_id: int, event: dict) -> bool:
    return int(event["pu"]) == previous_update_id


def apply_levels(book: dict[float, float], updates: list[list[str]]) -> None:
    """Apply absolute quantities; zero quantity deletes a price level."""
    for price_text, quantity_text in updates:
        price, quantity = float(price_text), float(quantity_text)
        if price <= 0 or quantity < 0:
            raise ValueError("depth prices must be positive and quantities non-negative")
        if quantity == 0:
            book.pop(price, None)
        else:
            book[price] = quantity


def top_of_book_ofi(
    previous_bids: dict[float, float],
    previous_asks: dict[float, float],
    current_bids: dict[float, float],
    current_asks: dict[float, float],
) -> float:
    """Return normalized best-quote OFI using standard queue-change signs."""
    if not previous_bids or not previous_asks or not current_bids or not current_asks:
        return 0.0
    old_bid_price, old_bid_qty = max(previous_bids.items())
    old_ask_price, old_ask_qty = min(previous_asks.items())
    new_bid_price, new_bid_qty = max(current_bids.items())
    new_ask_price, new_ask_qty = min(current_asks.items())
    bid_flow = (new_bid_qty if new_bid_price >= old_bid_price else 0.0) - (
        old_bid_qty if new_bid_price <= old_bid_price else 0.0
    )
    ask_flow = -(new_ask_qty if new_ask_price <= old_ask_price else 0.0) + (
        old_ask_qty if new_ask_price >= old_ask_price else 0.0
    )
    denominator = abs(bid_flow) + abs(ask_flow)
    return (bid_flow + ask_flow) / denominator if denominator > 0 else 0.0

def book_metrics(bids: dict[float, float], asks: dict[float, float], levels: int = 10) -> dict:
    if levels < 1:
        raise ValueError("levels must be positive")
    top_bids = sorted(bids.items(), reverse=True)[:levels]
    top_asks = sorted(asks.items())[:levels]
    if not top_bids or not top_asks:
        return {"best_bid": None, "best_ask": None, "spread_bps": None,
                "depth_imbalance": None, "bid_depth": 0.0, "ask_depth": 0.0}
    best_bid, best_ask = top_bids[0][0], top_asks[0][0]
    mid = (best_bid + best_ask) / 2.0
    bid_depth = sum(quantity for _, quantity in top_bids)
    ask_depth = sum(quantity for _, quantity in top_asks)
    total = bid_depth + ask_depth
    return {
        "best_bid": best_bid,
        "best_ask": best_ask,
        "spread_bps": (best_ask - best_bid) / mid * 10_000.0 if mid > 0 else None,
        "depth_imbalance": (bid_depth - ask_depth) / total if total > 0 else None,
        "bid_depth": bid_depth,
        "ask_depth": ask_depth,
    }


def fetch_snapshot(symbol: str, limit: int) -> dict:
    query = urlencode({"symbol": symbol, "limit": limit})
    request = Request(
        f"{REST_ROOT}/fapi/v1/depth?{query}",
        headers={"User-Agent": USER_AGENT},
    )
    with urlopen(request, timeout=30) as response:
        snapshot = json.loads(response.read())
    if "lastUpdateId" not in snapshot or "bids" not in snapshot or "asks" not in snapshot:
        raise ValueError("Binance returned an invalid depth snapshot")
    return snapshot


def write_record(stream, record: dict) -> None:
    stream.write(json.dumps(record, separators=(",", ":"), allow_nan=False) + "\n")
    stream.flush()


def normalize_liquidation_event(event: dict, symbol: str) -> dict:
    """Normalize Binance force-order snapshot; SELL liquidates longs, BUY shorts."""
    order = event.get("o", {})
    side = order.get("S")
    liquidation_side = "long" if side == "SELL" else "short" if side == "BUY" else None
    return {
        "record_type": "liquidation_snapshot",
        "symbol": symbol.upper(),
        "event_time_ms": int(event.get("E", 0)),
        "trade_time_ms": int(order.get("T", event.get("E", 0))),
        "order_id": str(order.get("i", "")),
        "exchange_side": side,
        "liquidation_side": liquidation_side,
        "price": str(order.get("p", "0")),
        "average_price": str(order.get("ap", "0")),
        "original_quantity": str(order.get("q", "0")),
        "last_filled_quantity": str(order.get("l", "0")),
        "accumulated_quantity": str(order.get("z", "0")),
        "status": order.get("X"),
    }


async def record_liquidations(symbol: str, duration_seconds: float, output_root: Path) -> dict:
    import websockets

    if duration_seconds <= 0:
        raise ValueError("duration_seconds must be positive")
    symbol = symbol.upper()
    if not symbol.isalnum():
        raise ValueError("symbol must contain only letters and digits")
    destination = output_root / symbol / "liquidations.jsonl"
    destination.parent.mkdir(parents=True, exist_ok=True)
    deadline = time.monotonic() + duration_seconds
    written = snapshots = reconnects = 0
    url = f"{WS_ROOT}/{symbol.lower()}@forceOrder"
    with destination.open("a", encoding="utf-8") as output:
        while time.monotonic() < deadline:
            try:
                async with websockets.connect(url, ping_interval=20, ping_timeout=20, max_queue=1000) as websocket:
                    while time.monotonic() < deadline:
                        timeout = max(0.1, min(10.0, deadline - time.monotonic()))
                        try:
                            message = await asyncio.wait_for(websocket.recv(), timeout=timeout)
                        except asyncio.TimeoutError:
                            continue
                        event = json.loads(message)
                        if event.get("e") != "forceOrder":
                            continue
                        record = normalize_liquidation_event(event, symbol)
                        record["received_at_ms"] = int(time.time() * 1000)
                        write_record(output, record)
                        written += 1
                        snapshots += 1
            except asyncio.CancelledError:
                raise
            except Exception as exc:
                reconnects += 1
                write_record(output, {
                    "record_type": "liquidation_recorder_error",
                    "symbol": symbol,
                    "received_at_ms": int(time.time() * 1000),
                    "error": f"{type(exc).__name__}: {exc}",
                })
                written += 1
                await asyncio.sleep(min(2 * reconnects, 30))
    return {"symbol": symbol, "output": str(destination),
            "records_written": written, "liquidation_snapshots": snapshots,
            "reconnects": reconnects}

async def record_symbol(symbol: str, duration_seconds: float, output_root: Path,
                         snapshot_limit: int = 1000, update_speed_ms: int = 100) -> dict:
    import websockets

    if duration_seconds <= 0:
        raise ValueError("duration_seconds must be positive")
    if snapshot_limit not in (100, 500, 1000):
        raise ValueError("snapshot_limit must be 100, 500 or 1000")
    if update_speed_ms not in (100, 250, 500):
        raise ValueError("update_speed_ms must be 100, 250 or 500")
    symbol = symbol.upper()
    if not symbol.isalnum():
        raise ValueError("symbol must contain only letters and digits")
    destination = output_root / symbol / "depth.jsonl"
    destination.parent.mkdir(parents=True, exist_ok=True)
    deadline = time.monotonic() + duration_seconds
    written = gaps = reconnects = synced_events = 0
    stream_url = f"{WS_ROOT}/{symbol.lower()}@depth@{update_speed_ms}ms"

    with destination.open("a", encoding="utf-8") as output:
        while time.monotonic() < deadline:
            try:
                async with websockets.connect(
                    stream_url, ping_interval=20, ping_timeout=20, max_queue=1000
                ) as websocket:
                    queue: asyncio.Queue = asyncio.Queue(maxsize=20_000)

                    async def receive() -> None:
                        async for message in websocket:
                            await queue.put(json.loads(message))

                    reader = asyncio.create_task(receive())
                    try:
                        # Start buffering first, then fetch the REST snapshot.
                        snapshot = await asyncio.to_thread(fetch_snapshot, symbol, snapshot_limit)
                        snapshot_id = int(snapshot["lastUpdateId"])
                        bids = {float(p): float(q) for p, q in snapshot["bids"] if float(q) > 0}
                        asks = {float(p): float(q) for p, q in snapshot["asks"] if float(q) > 0}
                        write_record(output, {
                            "record_type": "snapshot",
                            "symbol": symbol,
                            "received_at_ms": int(time.time() * 1000),
                            "lastUpdateId": snapshot_id,
                            "bids": snapshot["bids"],
                            "asks": snapshot["asks"],
                            "book_synced": False,
                        })
                        written += 1
                        synced = False
                        previous_id = snapshot_id

                        while time.monotonic() < deadline:
                            if reader.done():
                                exception = reader.exception()
                                if exception:
                                    raise exception
                                raise ConnectionError("depth stream ended")
                            try:
                                event = await asyncio.wait_for(queue.get(), timeout=10)
                            except asyncio.TimeoutError:
                                continue
                            if event.get("e") != "depthUpdate":
                                continue
                            final_id = int(event["u"])
                            if final_id < previous_id:
                                continue
                            if not synced:
                                if not initial_event_bridges(snapshot_id, event):
                                    # A newer first event means the snapshot is stale;
                                    # discard this buffer and resynchronize.
                                    gaps += 1
                                    snapshot = await asyncio.to_thread(fetch_snapshot, symbol, snapshot_limit)
                                    snapshot_id = int(snapshot["lastUpdateId"])
                                    bids = {float(p): float(q) for p, q in snapshot["bids"] if float(q) > 0}
                                    asks = {float(p): float(q) for p, q in snapshot["asks"] if float(q) > 0}
                                    previous_id = snapshot_id
                                    write_record(output, {
                                        "record_type": "resync_snapshot",
                                        "symbol": symbol,
                                        "received_at_ms": int(time.time() * 1000),
                                        "lastUpdateId": snapshot_id,
                                        "bids": snapshot["bids"],
                                        "asks": snapshot["asks"],
                                        "book_synced": False,
                                    })
                                    written += 1
                                    continue
                                synced = True
                            elif not event_is_contiguous(previous_id, event):
                                gaps += 1
                                write_record(output, {
                                    "record_type": "sequence_gap",
                                    "symbol": symbol,
                                    "received_at_ms": int(time.time() * 1000),
                                    "previous_update_id": previous_id,
                                    "event_U": int(event["U"]),
                                    "event_u": final_id,
                                    "event_pu": int(event["pu"]),
                                    "book_synced": False,
                                })
                                written += 1
                                synced = False
                                snapshot = await asyncio.to_thread(fetch_snapshot, symbol, snapshot_limit)
                                snapshot_id = int(snapshot["lastUpdateId"])
                                bids = {float(p): float(q) for p, q in snapshot["bids"] if float(q) > 0}
                                asks = {float(p): float(q) for p, q in snapshot["asks"] if float(q) > 0}
                                previous_id = snapshot_id
                                write_record(output, {
                                    "record_type": "resync_snapshot",
                                    "symbol": symbol,
                                    "received_at_ms": int(time.time() * 1000),
                                    "lastUpdateId": snapshot_id,
                                    "bids": snapshot["bids"],
                                    "asks": snapshot["asks"],
                                    "book_synced": False,
                                })
                                written += 1
                                continue

                            previous_bids, previous_asks = dict(bids), dict(asks)
                            apply_levels(bids, event.get("b", []))
                            apply_levels(asks, event.get("a", []))
                            previous_id = final_id
                            metrics = book_metrics(bids, asks, levels=10)
                            metrics["order_flow_imbalance"] = top_of_book_ofi(
                                previous_bids, previous_asks, bids, asks
                            )
                            write_record(output, {
                                "record_type": "depth_update",
                                "symbol": symbol,
                                "event_time_ms": int(event["E"]),
                                "transaction_time_ms": int(event["T"]),
                                "received_at_ms": int(time.time() * 1000),
                                "first_update_id": int(event["U"]),
                                "final_update_id": final_id,
                                "previous_final_update_id": int(event["pu"]),
                                "bids": event.get("b", []),
                                "asks": event.get("a", []),
                                "book_synced": True,
                                "metrics": metrics,
                            })
                            written += 1
                            synced_events += 1
                    finally:
                        reader.cancel()
                        await asyncio.gather(reader, return_exceptions=True)
            except asyncio.CancelledError:
                raise
            except Exception as exc:
                reconnects += 1
                write_record(output, {
                    "record_type": "recorder_error",
                    "symbol": symbol,
                    "received_at_ms": int(time.time() * 1000),
                    "error": f"{type(exc).__name__}: {exc}",
                    "book_synced": False,
                })
                written += 1
                await asyncio.sleep(min(2 * reconnects, 30))

    return {
        "symbol": symbol,
        "output": str(destination),
        "records_written": written,
        "synced_depth_events": synced_events,
        "sequence_gaps": gaps,
        "reconnects": reconnects,
    }


async def run(args) -> None:
    tasks = []
    for symbol in args.symbols:
        tasks.append(record_symbol(symbol, args.minutes * 60, args.output, args.snapshot_limit, args.speed))
        tasks.append(record_liquidations(symbol, args.minutes * 60, args.output))
    results = await asyncio.gather(*tasks)
    print(json.dumps(results, indent=2))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--symbols", nargs="+", default=["BTCUSDT", "ETHUSDT"])
    parser.add_argument("--minutes", type=float, default=60.0)
    parser.add_argument("--speed", type=int, choices=(100, 250, 500), default=100)
    parser.add_argument("--snapshot-limit", type=int, choices=(100, 500, 1000), default=1000)
    parser.add_argument("--output", type=Path, default=Path("data/binance_um_live"))
    args = parser.parse_args()
    if args.minutes <= 0:
        parser.error("--minutes must be positive")
    asyncio.run(run(args))


if __name__ == "__main__":
    main()
