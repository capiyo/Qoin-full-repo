"""Download reproducible Binance USD-M Futures research inputs.

Bulk aggTrades and 1m klines come from Binance Public Data archives. Funding and
open-interest history come from the public USD-M Futures REST API. Historical
L2 order-book snapshots are NOT supplied by this script; capture them prospectively.
"""
from __future__ import annotations

import argparse
import calendar
import csv
from datetime import date, datetime, timedelta, timezone
import hashlib
import io
import json
from pathlib import Path
import time
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode
from urllib.request import Request, urlopen
import zipfile

ARCHIVE_ROOT = "https://data.binance.vision/data/futures/um"
FAPI_ROOT = "https://fapi.binance.com"
USER_AGENT = "QoinResearchData/1.0"


def parse_date(value: str) -> date:
    try:
        return date.fromisoformat(value)
    except ValueError as exc:
        raise argparse.ArgumentTypeError("date must be YYYY-MM-DD") from exc


def archive_periods(start: date, end: date) -> list[tuple[str, str]]:
    """Use monthly archives only for complete months; daily archives at range edges."""
    if end < start:
        raise ValueError("end date must not precede start date")
    result: list[tuple[str, str]] = []
    current = start
    while current <= end:
        last = date(current.year, current.month, calendar.monthrange(current.year, current.month)[1])
        if current.day == 1 and last <= end:
            result.append(("monthly", current.strftime("%Y-%m")))
            current = last + timedelta(days=1)
        else:
            result.append(("daily", current.isoformat()))
            current += timedelta(days=1)
    return result


def _get_bytes(url: str, attempts: int = 5) -> bytes:
    for attempt in range(attempts):
        request = Request(url, headers={"User-Agent": USER_AGENT})
        try:
            with urlopen(request, timeout=90) as response:
                return response.read()
        except HTTPError as exc:
            if exc.code == 404:
                raise FileNotFoundError(f"Binance archive not found: {url}") from exc
            if exc.code not in (418, 429, 500, 502, 503, 504) or attempt == attempts - 1:
                raise
            delay = float(exc.headers.get("Retry-After", 2 ** attempt))
            time.sleep(min(max(delay, 1.0), 60.0))
        except URLError:
            if attempt == attempts - 1:
                raise
            time.sleep(min(2 ** attempt, 30))
    raise RuntimeError(f"download failed after {attempts} attempts: {url}")


def _api_json(path: str, params: dict, attempts: int = 5):
    query = urlencode(params)
    url = f"{FAPI_ROOT}{path}?{query}"
    payload = _get_bytes(url, attempts=attempts)
    try:
        return json.loads(payload)
    except json.JSONDecodeError as exc:
        raise ValueError(f"Binance returned invalid JSON for {path}") from exc


def _zip_csv_rows(payload: bytes):
    with zipfile.ZipFile(io.BytesIO(payload)) as archive:
        corrupt = archive.testzip()
        if corrupt:
            raise ValueError(f"archive CRC failure in {corrupt}")
        csv_names = [name for name in archive.namelist() if name.lower().endswith(".csv")]
        if len(csv_names) != 1:
            raise ValueError(f"expected one CSV in archive, found {len(csv_names)}")
        with archive.open(csv_names[0]) as stream:
            text = io.TextIOWrapper(stream, encoding="utf-8", newline="")
            yield from csv.reader(text)


def download_archive_series(symbol: str, kind: str, interval: str | None,
                            start_ms: int, end_ms: int, start: date, end: date,
                            output: Path) -> dict:
    if kind not in ("aggTrades", "klines"):
        raise ValueError("unsupported archive kind")
    timestamp_index = 5 if kind == "aggTrades" else 0
    output.parent.mkdir(parents=True, exist_ok=True)
    written = 0
    headers = None
    sha = hashlib.sha256()
    with output.open("w", encoding="utf-8", newline="") as target:
        writer = csv.writer(target)
        for period_type, period in archive_periods(start, end):
            if kind == "aggTrades":
                filename = f"{symbol}-aggTrades-{period}.zip"
                relative = f"{period_type}/aggTrades/{symbol}/{filename}"
            else:
                filename = f"{symbol}-{interval}-{period}.zip"
                relative = f"{period_type}/klines/{symbol}/{interval}/{filename}"
            url = f"{ARCHIVE_ROOT}/{relative}"
            try:
                payload = _get_bytes(url)
            except FileNotFoundError:
                # Missing archive is a hard data-gap signal, not silently skipped.
                raise
            sha.update(payload)
            for row in _zip_csv_rows(payload):
                if not row:
                    continue
                try:
                    timestamp = int(row[timestamp_index])
                except (ValueError, IndexError):
                    if headers is None:
                        headers = row
                        writer.writerow(row)
                    continue
                if start_ms <= timestamp <= end_ms:
                    writer.writerow(row)
                    written += 1
    return {
        "path": str(output),
        "rows": written,
        "archive_sha256": sha.hexdigest(),
        "timestamp_unit": "milliseconds",
        "source": "Binance Public Data",
    }


def fetch_paginated(symbol: str, endpoint: str, start_ms: int, end_ms: int,
                    limit: int, time_field: str, extra: dict | None = None) -> list[dict]:
    rows: list[dict] = []
    cursor = start_ms
    while cursor <= end_ms:
        params = {"symbol": symbol, "startTime": cursor, "endTime": end_ms, "limit": limit}
        if extra:
            params.update(extra)
        batch = _api_json(endpoint, params)
        if not isinstance(batch, list):
            raise ValueError(f"unexpected response from {endpoint}: expected a list")
        if not batch:
            break
        batch.sort(key=lambda item: int(item[time_field]))
        fresh = [item for item in batch if cursor <= int(item[time_field]) <= end_ms]
        rows.extend(fresh)
        last = int(batch[-1][time_field])
        if last < cursor or last >= end_ms or len(batch) < limit:
            break
        cursor = last + 1
        time.sleep(0.2)
    return rows


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8") as stream:
        for row in rows:
            stream.write(json.dumps(row, sort_keys=True) + "\n")


def collect(symbol: str, start: date, end: date, root: Path) -> dict:
    start_ms = int(datetime.combine(start, datetime.min.time(), timezone.utc).timestamp() * 1000)
    end_ms = int(datetime.combine(end + timedelta(days=1), datetime.min.time(), timezone.utc).timestamp() * 1000) - 1
    folder = root / symbol
    archive_info = {
        "aggTrades": download_archive_series(
            symbol, "aggTrades", None, start_ms, end_ms, start, end, folder / "aggTrades.csv"
        ),
        "klines_1m": download_archive_series(
            symbol, "klines", "1m", start_ms, end_ms, start, end, folder / "klines_1m.csv"
        ),
    }
    funding = fetch_paginated(symbol, "/fapi/v1/fundingRate", start_ms, end_ms, 1000, "fundingTime")
    write_jsonl(folder / "funding_rate.jsonl", funding)

    now_ms = int(time.time() * 1000)
    oi_available = start_ms >= now_ms - 30 * 24 * 60 * 60 * 1000
    oi: list[dict] = []
    if oi_available:
        oi = fetch_paginated(
            symbol, "/futures/data/openInterestHist", start_ms, end_ms,
            500, "timestamp", {"period": "5m"},
        )
        write_jsonl(folder / "open_interest_5m.jsonl", oi)
    else:
        (folder / "open_interest_5m.NOT_AVAILABLE.txt").write_text(
            "Binance's public open-interest history endpoint only exposes the latest month.\n",
            encoding="utf-8",
        )
    return {
        "symbol": symbol,
        "start_utc": start.isoformat(),
        "end_utc_inclusive": end.isoformat(),
        "archive_data": archive_info,
        "funding_rate_rows": len(funding),
        "open_interest_5m_rows": len(oi),
        "open_interest_history_available": oi_available,
        "historical_order_book_snapshots": "NOT_DOWNLOADED: capture prospectively via depth stream + snapshot synchronization",
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--symbols", nargs="+", default=["BTCUSDT", "ETHUSDT"])
    parser.add_argument("--start", type=parse_date, required=True, help="UTC start date YYYY-MM-DD")
    parser.add_argument("--end", type=parse_date, required=True, help="UTC end date YYYY-MM-DD")
    parser.add_argument("--output", type=Path, default=Path("data/binance_um"))
    args = parser.parse_args()
    if args.end < args.start:
        parser.error("--end must not precede --start")
    summaries = [collect(symbol.upper(), args.start, args.end, args.output) for symbol in args.symbols]
    manifest = {
        "schema_version": 1,
        "venue": "Binance USD-M Futures",
        "created_utc": datetime.now(timezone.utc).isoformat(),
        "symbols": summaries,
        "limitations": [
            "Historical L2 order-book snapshots are not included.",
            "Open-interest history is limited to the latest month by the public endpoint.",
            "This dataset is research input, not a live trading signal.",
        ],
    }
    manifest_path = args.output / "manifest.json"
    manifest_path.parent.mkdir(parents=True, exist_ok=True)
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"manifest": str(manifest_path), "symbols": summaries}, indent=2))


if __name__ == "__main__":
    main()
