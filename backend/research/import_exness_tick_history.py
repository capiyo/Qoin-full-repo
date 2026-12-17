"""Import Exness public historical bid/ask tick CSV or ZIP files into Qoin.

The import is idempotent per source-file SHA-256 and row index. It only stores
historical quote observations; it never fabricates trade volume or fills.
"""
from __future__ import annotations

import argparse
import csv
import hashlib
import io
import json
import math
import os
import re
import zipfile
from collections import defaultdict
from datetime import datetime, timezone
from pathlib import Path
from typing import Any
from urllib.error import HTTPError, URLError
from urllib.parse import urljoin
from urllib.request import Request, urlopen


def _header_map(headers: list[str]) -> dict[str, str]:
    normalized = {re.sub(r"[^a-z0-9]", "", header.lower()): header for header in headers}
    aliases = {
        "symbol": ("symbol", "instrument", "pair"),
        "timestamp": ("timestamp", "time", "datetime", "timeutc", "timemsc", "timestampms"),
        "bid": ("bid", "bidprice"),
        "ask": ("ask", "askprice"),
    }
    found: dict[str, str] = {}
    for target, names in aliases.items():
        for name in names:
            if name in normalized:
                found[target] = normalized[name]
                break
    if not {"timestamp", "bid", "ask"}.issubset(found):
        raise ValueError("CSV must contain timestamp, bid and ask columns")
    return found


def _timestamp_ms(value: str) -> int:
    raw = value.strip()
    if not raw:
        raise ValueError("empty timestamp")
    if re.fullmatch(r"\d+(?:\.\d+)?", raw):
        number = float(raw)
        if number >= 1e12:
            return int(number)
        if number >= 1e9:
            return int(number * 1000)
        raise ValueError("numeric timestamp is not epoch seconds or milliseconds")
    parsed = datetime.fromisoformat(raw.replace("Z", "+00:00"))
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=timezone.utc)
    return int(parsed.astimezone(timezone.utc).timestamp() * 1000)


def parse_exness_tick_file(
    raw: bytes,
    *,
    symbol_override: str | None = None,
) -> tuple[str, dict[str, list[dict[str, Any]]], int]:
    """Return file SHA-256, per-instrument batches of normalized quote rows, invalid count."""
    source_hash = hashlib.sha256(raw).hexdigest()
    csv_payloads: list[bytes]
    if zipfile.is_zipfile(io.BytesIO(raw)):
        with zipfile.ZipFile(io.BytesIO(raw)) as archive:
            names = [name for name in archive.namelist() if name.lower().endswith(".csv")]
            if not names:
                raise ValueError("ZIP archive contains no CSV tick history")
            csv_payloads = [archive.read(name) for name in sorted(names)]
    else:
        csv_payloads = [raw]

    rows_by_symbol: dict[str, list[dict[str, Any]]] = defaultdict(list)
    invalid = 0
    row_index = 0
    for payload in csv_payloads:
        text = payload.decode("utf-8-sig")
        sample = text[:8192]
        try:
            dialect = csv.Sniffer().sniff(sample, delimiters=",;\t")
        except csv.Error:
            dialect = csv.excel
        reader = csv.DictReader(io.StringIO(text), dialect=dialect)
        if not reader.fieldnames:
            raise ValueError("CSV file has no header row")
        columns = _header_map(list(reader.fieldnames))
        for row in reader:
            current_index = row_index
            row_index += 1
            try:
                instrument = (symbol_override or row.get(columns.get("symbol", ""), "")).strip().upper()
                if not instrument or not re.fullmatch(r"[A-Z0-9._-]{1,48}", instrument):
                    raise ValueError("missing or invalid instrument")
                timestamp = _timestamp_ms(str(row.get(columns["timestamp"], "")))
                bid = float(str(row.get(columns["bid"], "")).strip())
                ask = float(str(row.get(columns["ask"], "")).strip())
                if timestamp <= 0 or not (bid > 0 and ask >= bid and math.isfinite(bid) and math.isfinite(ask)):
                    raise ValueError("invalid timestamp or bid/ask quote")
                rows_by_symbol[instrument].append({
                    "row_index": current_index,
                    "ts_ms": timestamp,
                    "bid": bid,
                    "ask": ask,
                })
            except (TypeError, ValueError, OverflowError):
                invalid += 1
    if not rows_by_symbol:
        raise ValueError("no valid Exness historical bid/ask rows were found")
    return source_hash, dict(rows_by_symbol), invalid


def import_exness_file(
    input_path: str | Path,
    *,
    base_url: str | None = None,
    gateway_url: str | None = None,
    maintenance_token: str | None = None,
    symbol_override: str | None = None,
    batch_size: int = 1000,
    timeout_seconds: float = 60.0,
) -> dict[str, Any]:
    if not 1 <= batch_size <= 5000:
        raise ValueError("batch_size must be between 1 and 5000")
    if not 0 < timeout_seconds <= 120:
        raise ValueError("timeout_seconds must be in (0, 120]")
    token = maintenance_token or os.environ.get("QOIN_LEDGER_MAINTENANCE_TOKEN", "")
    if not token.strip():
        raise ValueError("QOIN_LEDGER_MAINTENANCE_TOKEN is required")
    raw = Path(input_path).read_bytes()
    file_hash, rows_by_symbol, invalid = parse_exness_tick_file(raw, symbol_override=symbol_override)
    if invalid:
        raise ValueError(f"source file contains {invalid} invalid rows; no partial import or manifest was created")
    if gateway_url:
        root = gateway_url.rstrip("/")
        import_path = "api/v1/market-data/import/exness-ticks"
        manifest_path = "api/v1/datasets"
    else:
        root = (base_url or os.environ.get("QOIN_AXUM_INTERNAL_URL") or "http://127.0.0.1:8081").rstrip("/")
        import_path = "internal/market-data/import/exness-ticks"
        manifest_path = "internal/datasets"
    endpoint = urljoin(root + "/", import_path)
    manifest_endpoint = urljoin(root + "/", manifest_path)
    imported = 0
    duplicates = 0
    batches = 0
    for instrument, rows in sorted(rows_by_symbol.items()):
        for offset in range(0, len(rows), batch_size):
            batch = rows[offset:offset + batch_size]
            body = json.dumps({
                "instrument": instrument,
                "source_file_sha256": file_hash,
                "ticks": batch,
            }, allow_nan=False).encode("utf-8")
            request = Request(
                endpoint,
                data=body,
                headers={
                    "accept": "application/json",
                    "content-type": "application/json",
                    "x-qoin-ledger-maintenance-token": token,
                },
                method="POST",
            )
            try:
                with urlopen(request, timeout=timeout_seconds) as response:
                    result = json.loads(response.read().decode("utf-8"))
            except HTTPError as error:
                detail = error.read().decode("utf-8", errors="replace")
                raise RuntimeError(f"Exness tick import returned HTTP {error.code}: {detail}") from None
            except (URLError, TimeoutError, OSError):
                raise RuntimeError("Qoin historical import endpoint is unavailable") from None
            if not isinstance(result, dict) or result.get("status") != "imported":
                raise RuntimeError("Qoin returned an invalid Exness import response")
            imported += int(result.get("events_inserted", 0))
            duplicates += int(result.get("duplicate_events", 0))
            batches += 1
    manifests: dict[str, Any] = {}
    for instrument, rows in sorted(rows_by_symbol.items()):
        manifest_request = Request(
            manifest_endpoint,
            data=json.dumps({
                "symbol": instrument + "_EXNESS",
                "venue": "exness",
                "from_ts_ms": min(row["ts_ms"] for row in rows),
                "to_ts_ms": max(row["ts_ms"] for row in rows),
                "max_gap_ms": 60_000,
            }).encode("utf-8"),
            headers={
                "accept": "application/json",
                "content-type": "application/json",
                "x-qoin-ledger-maintenance-token": token,
            },
            method="POST",
        )
        try:
            with urlopen(manifest_request, timeout=timeout_seconds) as response:
                manifests[instrument] = json.loads(response.read().decode("utf-8"))
        except HTTPError as error:
            detail = error.read().decode("utf-8", errors="replace")
            raise RuntimeError(f"Exness dataset manifest returned HTTP {error.code}: {detail}") from None
        except (URLError, TimeoutError, OSError):
            raise RuntimeError("Qoin dataset manifest endpoint is unavailable") from None
    return {
        "status": "completed",
        "source_file_sha256": file_hash,
        "instruments": sorted(rows_by_symbol),
        "valid_ticks": sum(len(rows) for rows in rows_by_symbol.values()),
        "invalid_rows": invalid,
        "batches": batches,
        "events_inserted": imported,
        "duplicate_events": duplicates,
        "dataset_manifests": manifests,
        "historical_only": True,
        "execution_liquidity_available": False,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", required=True, help="Exness CSV or ZIP tick-history file")
    parser.add_argument("--symbol", default=None, help="Override symbol when the CSV has no instrument column")
    parser.add_argument("--batch-size", type=int, default=1000)
    parser.add_argument("--base-url", default=None, help="Axum internal URL; defaults to QOIN_AXUM_INTERNAL_URL")
    parser.add_argument("--gateway-url", default=None, help="Public Drogon gateway URL; uses /api/v1 routes")
    args = parser.parse_args()
    result = import_exness_file(
        args.input, base_url=args.base_url, gateway_url=args.gateway_url, symbol_override=args.symbol, batch_size=args.batch_size
    )
    print(json.dumps(result, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
