"""Qoin's provider-neutral MetaTrader 5 bridge.

Run on a Windows host where the broker's MT5 terminal is installed and logged in.
The service is localhost-only by default. Remote exposure requires HTTPS and a
long random bearer token. It never accepts broker passwords over HTTP.
"""
from __future__ import annotations

import hashlib
import hmac
import json
import os
import sqlite3
import ssl
import threading
import time
from datetime import datetime, timedelta, timezone
from decimal import Decimal
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, unquote, urlparse

try:
    import MetaTrader5 as mt5
except ImportError:  # Keep health/config diagnostics available before terminal setup.
    mt5 = None

HOST = os.getenv("QOIN_MT5_BRIDGE_HOST", "127.0.0.1")
PORT = int(os.getenv("QOIN_MT5_BRIDGE_PORT", "8765"))
TOKEN = os.getenv("QOIN_MT5_BRIDGE_TOKEN", "")
DB_PATH = os.getenv("QOIN_MT5_IDEMPOTENCY_DB", "qoin_mt5_bridge.sqlite3")
ACCOUNT_MAP = json.loads(os.getenv("QOIN_MT5_ACCOUNT_MAP", "{}") or "{}")
LOCK = threading.RLock()
MAX_BODY = 1_000_000
MAGIC = 26012026


def now_ms() -> int:
    return time.time_ns() // 1_000_000


def decimal_text(value) -> str:
    return format(Decimal(str(value)), "f")


def comment_for(client_order_id: str) -> str:
    # MT5 order comments are short and broker-side truncation is common.
    return "Q" + hashlib.sha256(client_order_id.encode("utf-8")).hexdigest()[:24]


def db():
    connection = sqlite3.connect(DB_PATH, timeout=15)
    connection.execute("""
        CREATE TABLE IF NOT EXISTS broker_order_keys (
            broker_id TEXT NOT NULL,
            account_id TEXT NOT NULL,
            client_order_id TEXT NOT NULL,
            broker_comment TEXT NOT NULL,
            state TEXT NOT NULL,
            ticket TEXT,
            receipt_json TEXT,
            updated_at_ms INTEGER NOT NULL,
            PRIMARY KEY (broker_id, account_id, client_order_id),
            UNIQUE (broker_id, account_id, broker_comment)
        )
    """)
    connection.commit()
    return connection


def require_terminal():
    if mt5 is None:
        raise RuntimeError("MetaTrader5 Python package is not installed on this Windows bridge host")
    terminal_path = os.getenv("QOIN_MT5_TERMINAL_PATH")
    initialized = mt5.initialize(path=terminal_path) if terminal_path else mt5.initialize()
    if not initialized:
        raise RuntimeError("MT5 terminal initialization failed; open the terminal and sign in")
    return mt5


def account_for(broker_id: str, account_id: str):
    allowed = ACCOUNT_MAP.get(broker_id, [])
    if str(account_id) not in {str(value) for value in allowed}:
        raise PermissionError("broker account is not allowlisted on this bridge")
    terminal = require_terminal()
    account = terminal.account_info()
    if account is None or str(account.login) != str(account_id):
        raise PermissionError("active MT5 terminal account does not match requested account")
    if not account.server:
        raise RuntimeError("MT5 terminal has no connected trade server")
    return terminal, account


def symbol_for(terminal, symbol: str):
    if not symbol or len(symbol) > 32 or not all(c.isalnum() or c in "._-" for c in symbol):
        raise ValueError("invalid MT5 symbol")
    info = terminal.symbol_info(symbol)
    if info is None:
        raise LookupError("symbol is not available on the connected broker account")
    if not info.visible and not terminal.symbol_select(symbol, True):
        raise RuntimeError("MT5 could not select the requested symbol")
    return info


def _pair_mid(terminal, from_currency: str, to_currency: str):
    direct = from_currency + to_currency
    inverse = to_currency + from_currency
    names = [item.name for item in (terminal.symbols_get() or [])]
    for pair, reverse in ((direct, False), (inverse, True)):
        candidates = [name for name in names if name.upper() == pair or
                      name.upper().startswith(pair + ".") or name.upper().startswith(pair + "_") or
                      name.upper().startswith(pair + "#")]
        for symbol in candidates:
            info = terminal.symbol_info(symbol)
            if info and not info.visible:
                terminal.symbol_select(symbol, True)
            tick = terminal.symbol_info_tick(symbol) if info else None
            if tick and tick.bid > 0 and tick.ask >= tick.bid:
                mid = (Decimal(str(tick.bid)) + Decimal(str(tick.ask))) / 2
                return Decimal("1") / mid if reverse else mid
    return None


def conversion_rate(terminal, from_currency: str, to_currency: str) -> Decimal:
    if from_currency == to_currency:
        return Decimal("1")
    direct = _pair_mid(terminal, from_currency, to_currency)
    if direct is not None:
        return direct
    # Common cross-currency accounts can often convert through USD.
    if from_currency != "USD" and to_currency != "USD":
        left = _pair_mid(terminal, from_currency, "USD")
        right = _pair_mid(terminal, "USD", to_currency)
        if left is not None and right is not None:
            return left * right
    raise ValueError(f"no live conversion quote for {from_currency}/{to_currency}")


def snapshot(broker_id: str, account_id: str):
    terminal, account = account_for(broker_id, account_id)
    positions = terminal.positions_get()
    if positions is None:
        raise RuntimeError("MT5 positions query failed")
    pending_orders = terminal.orders_get()
    if pending_orders is None:
        raise RuntimeError("MT5 pending orders query failed")
    gross = Decimal("0")
    unrealized = Decimal("0")
    for position in positions:
        info = terminal.symbol_info(position.symbol)
        tick = terminal.symbol_info_tick(position.symbol)
        if info and tick and tick.bid > 0 and tick.ask >= tick.bid:
            quote_to_account = conversion_rate(terminal, info.currency_profit or account.currency, account.currency)
            midpoint = (Decimal(str(tick.bid)) + Decimal(str(tick.ask))) / 2
            gross += abs(Decimal(str(position.volume)) * midpoint *
                         Decimal(str(info.trade_contract_size)) * quote_to_account)
        unrealized += Decimal(str(position.profit)) + Decimal(str(position.swap))
    # Include pending order exposure in gross exposure so queued entries cannot
    # bypass Qoin's portfolio leverage cap.
    for order in pending_orders:
        info = terminal.symbol_info(order.symbol)
        volume = getattr(order, "volume_current", 0) or getattr(order, "volume_initial", 0)
        price = getattr(order, "price_open", 0)
        if info and volume and price:
            quote_to_account = conversion_rate(terminal, info.currency_profit or account.currency, account.currency)
            gross += abs(Decimal(str(volume)) * Decimal(str(price)) *
                         Decimal(str(info.trade_contract_size)) * quote_to_account)
    start_of_day = datetime.now(timezone.utc).replace(hour=0, minute=0, second=0, microsecond=0)
    deals = terminal.history_deals_get(start_of_day, datetime.now(timezone.utc)) or []
    realized = Decimal("0")
    for deal in deals:
        if deal.type in (terminal.DEAL_TYPE_BUY, terminal.DEAL_TYPE_SELL):
            realized += Decimal(str(deal.profit)) + Decimal(str(deal.commission)) + Decimal(str(deal.swap)) + Decimal(str(getattr(deal, "fee", 0)))
    terminal_info = terminal.terminal_info()
    return {
        "broker_id": broker_id, "account_id": str(account_id),
        "account_currency": account.currency,
        "account_healthy": bool(terminal_info and terminal_info.connected),
        "trading_enabled": bool(account.trade_allowed and account.trade_expert),
        "equity": decimal_text(account.equity),
        "available_margin": decimal_text(max(0.0, account.margin_free)),
        "gross_exposure": decimal_text(gross),
        "daily_realized_pnl": decimal_text(realized),
        "daily_unrealized_pnl": decimal_text(unrealized),
        "open_positions": len(positions),
        "observed_at_ms": now_ms(),
    }


def instrument_spec(broker_id: str, account_id: str, symbol: str):
    terminal, account = account_for(broker_id, account_id)
    info = symbol_for(terminal, symbol)
    path = (getattr(info, "path", "") or "").lower()
    if "commodit" in path or "metal" in path or "energy" in path:
        asset_class = "commodity"
    elif "crypto" in path or "cryptocurrency" in path:
        asset_class = "crypto"
    elif "stock" in path or "equity" in path:
        asset_class = "equity"
    elif "index" in path:
        asset_class = "index"
    else:
        asset_class = "forex"
    quote_currency = info.currency_profit or account.currency
    rate = conversion_rate(terminal, quote_currency, account.currency)
    tick_size = info.trade_tick_size or info.point
    if not info.trade_contract_size or not tick_size or not info.volume_step or not info.volume_min:
        raise ValueError("broker symbol metadata is incomplete")
    return {
        "instrument_id": symbol, "broker_id": broker_id, "venue_id": account.server,
        "broker_symbol": symbol, "asset_class": asset_class,
        "base_currency": info.currency_base or None,
        "quote_currency": quote_currency, "settlement_currency": account.currency,
        "quantity_unit": "lots", "contract_multiplier": decimal_text(info.trade_contract_size),
        "tick_size": decimal_text(tick_size), "quantity_step": decimal_text(info.volume_step),
        "minimum_quantity": decimal_text(info.volume_min), "minimum_notional": None,
        "price_currency_to_account_rate": decimal_text(rate),
        "conversion_rate_observed_at_ms": now_ms(),
    }


def latest_tick(broker_id: str, account_id: str, symbol: str):
    terminal, _ = account_for(broker_id, account_id)
    symbol_for(terminal, symbol)
    tick = terminal.symbol_info_tick(symbol)
    if tick is None:
        raise RuntimeError("MT5 returned no current market tick")
    flags = int(getattr(tick, "flags", 0) or 0)
    volume_real = float(getattr(tick, "volume_real", 0) or 0)
    volume = float(getattr(tick, "volume", 0) or 0)
    return {
        "broker_id": broker_id, "instrument_id": symbol,
        "time_msc": int(getattr(tick, "time_msc", 0) or now_ms()),
        "bid": float(getattr(tick, "bid", 0) or 0),
        "ask": float(getattr(tick, "ask", 0) or 0),
        "last": float(getattr(tick, "last", 0) or 0),
        "volume": volume, "volume_real": volume_real, "flags": flags,
        "side": "buy" if flags & int(getattr(terminal, "TICK_FLAG_BUY", 0)) else
                "sell" if flags & int(getattr(terminal, "TICK_FLAG_SELL", 0)) else None,
    }


def quote(broker_id: str, account_id: str, symbol: str):
    terminal, _ = account_for(broker_id, account_id)
    symbol_for(terminal, symbol)
    tick = terminal.symbol_info_tick(symbol)
    if tick is None or tick.bid <= 0 or tick.ask < tick.bid:
        raise RuntimeError("MT5 returned no valid bid/ask quote")
    return {
        "broker_id": broker_id, "account_id": str(account_id), "instrument_id": symbol,
        "bid": decimal_text(tick.bid), "ask": decimal_text(tick.ask),
        "observed_at_ms": int(tick.time_msc or now_ms()),
    }


def order_margin(broker_id: str, account_id: str, payload: dict):
    terminal, _ = account_for(broker_id, account_id)
    order = payload.get("order") or {}
    symbol = order.get("instrument_id", "")
    info = symbol_for(terminal, symbol)
    side = order.get("side")
    order_type_name = order.get("order_type", "market")
    if side not in ("buy", "sell"):
        raise ValueError("side must be buy or sell")
    if order_type_name == "limit":
        order_type = terminal.ORDER_TYPE_BUY_LIMIT if side == "buy" else terminal.ORDER_TYPE_SELL_LIMIT
    elif order_type_name == "stop":
        order_type = terminal.ORDER_TYPE_BUY_STOP if side == "buy" else terminal.ORDER_TYPE_SELL_STOP
    else:
        order_type = terminal.ORDER_TYPE_BUY if side == "buy" else terminal.ORDER_TYPE_SELL
    price = float(payload.get("reference_price", 0))
    volume = float(order.get("quantity", 0))
    if price <= 0 or volume <= 0:
        raise ValueError("positive reference price and quantity are required")
    step = Decimal(str(info.volume_step))
    minimum = Decimal(str(info.volume_min))
    quantity = Decimal(str(order.get("quantity")))
    if quantity < minimum or quantity > Decimal(str(info.volume_max)) or ((quantity - minimum) / step) != ((quantity - minimum) / step).to_integral_value():
        raise ValueError("quantity is outside broker volume limits or step")
    if order_type_name == "stop_limit":
        raise ValueError("MT5 stop-limit is not mapped by this bridge yet")
    margin = terminal.order_calc_margin(order_type, symbol, volume, price)
    if margin is None or margin < 0:
        raise RuntimeError("MT5 could not calculate required margin")
    return {"margin": decimal_text(margin), "currency": terminal.account_info().currency}


def _find_by_comment(terminal, comment: str):
    active = terminal.orders_get()
    if active:
        for order in active:
            if order.comment == comment:
                return order
    history = terminal.history_orders_get(datetime.now(timezone.utc) - timedelta(days=3650), datetime.now(timezone.utc))
    if history:
        for order in history:
            if order.comment == comment:
                return order
    return None


def _receipt(broker_id: str, account_id: str, client_order_id: str, ticket, status: str, raw=None):
    return {
        "broker_id": broker_id, "account_id": str(account_id),
        "client_order_id": client_order_id, "broker_order_id": str(ticket),
        "status": status, "accepted_at_ms": now_ms(), "raw_status": str(raw) if raw is not None else None,
    }


def submit_order(broker_id: str, account_id: str, payload: dict):
    terminal, account = account_for(broker_id, account_id)
    order = payload.get("order") or {}
    client_id = str(order.get("client_order_id", "")).strip()
    if not client_id or len(client_id) > 128:
        raise ValueError("stable client_order_id is required")
    if bool(order.get("reduce_only")):
        raise ValueError("reduce_only is not supported until an explicit position ticket is supplied")
    protective_stop = payload.get("protective_stop_price")
    if protective_stop is None or Decimal(str(protective_stop)) <= 0:
        raise ValueError("opening orders require a native protective stop")
    symbol = str(order.get("instrument_id", ""))
    info = symbol_for(terminal, symbol)
    volume = float(order.get("quantity", 0))
    if volume < info.volume_min or volume > info.volume_max:
        raise ValueError("quantity is outside broker volume limits")
    step = Decimal(str(info.volume_step))
    units = Decimal(str(order.get("quantity"))) / step
    if units != units.to_integral_value():
        raise ValueError("quantity does not match broker volume step")
    side = order.get("side")
    if side not in ("buy", "sell"):
        raise ValueError("side must be buy or sell")
    order_type = order.get("order_type")
    if order_type == "stop_limit":
        raise ValueError("MT5 stop-limit is not mapped by this bridge yet")
    if order_type == "market":
        action = terminal.TRADE_ACTION_DEAL
        native_type = terminal.ORDER_TYPE_BUY if side == "buy" else terminal.ORDER_TYPE_SELL
        tick = terminal.symbol_info_tick(symbol)
        if tick is None:
            raise RuntimeError("no current tick for market order")
        price = tick.ask if side == "buy" else tick.bid
    elif order_type in ("limit", "stop"):
        action = terminal.TRADE_ACTION_PENDING
        if order_type == "limit":
            native_type = terminal.ORDER_TYPE_BUY_LIMIT if side == "buy" else terminal.ORDER_TYPE_SELL_LIMIT
        else:
            native_type = terminal.ORDER_TYPE_BUY_STOP if side == "buy" else terminal.ORDER_TYPE_SELL_STOP
        price = float(order.get("limit_price") if order_type == "limit" else order.get("stop_price") or 0)
        if price <= 0:
            raise ValueError("pending order requires a valid limit/stop price")
    else:
        raise ValueError("unsupported order type")
    comment = comment_for(client_id)
    with LOCK:
        connection = db()
        row = connection.execute(
            "SELECT state,ticket,receipt_json,broker_comment FROM broker_order_keys WHERE broker_id=? AND account_id=? AND client_order_id=?",
            (broker_id, str(account_id), client_id),
        ).fetchone()
        if row:
            state, ticket, receipt_json, stored_comment = row
            if receipt_json:
                connection.close()
                return json.loads(receipt_json)
            found = _find_by_comment(terminal, stored_comment)
            if found:
                receipt = _receipt(broker_id, account_id, client_id, found.ticket, order_state_name(terminal, found), found.state)
                connection.execute(
                    "UPDATE broker_order_keys SET state='accepted',ticket=?,receipt_json=?,updated_at_ms=? WHERE broker_id=? AND account_id=? AND client_order_id=?",
                    (str(found.ticket), json.dumps(receipt), now_ms(), broker_id, str(account_id), client_id),
                )
                connection.commit()
                connection.close()
                return receipt
            connection.close()
            raise RuntimeError("submission outcome is unknown; reconcile manually, never resubmit automatically")
        connection.execute(
            "INSERT INTO broker_order_keys(broker_id,account_id,client_order_id,broker_comment,state,updated_at_ms) VALUES(?,?,?,?,?,?)",
            (broker_id, str(account_id), client_id, comment, "submitting", now_ms()),
        )
        connection.commit()
        request = {
            "action": action, "symbol": symbol, "volume": volume, "type": native_type,
            "price": price, "sl": float(protective_stop), "deviation": 20,
            "magic": MAGIC, "comment": comment,
            "type_time": terminal.ORDER_TIME_GTC,
            "type_filling": (terminal.ORDER_FILLING_RETURN if order_type_name in ("limit", "stop") else terminal.ORDER_FILLING_FOK if info.filling_mode & terminal.SYMBOL_FILLING_FOK else terminal.ORDER_FILLING_IOC if info.filling_mode & terminal.SYMBOL_FILLING_IOC else terminal.ORDER_FILLING_RETURN),
        }
        check = terminal.order_check(request)
        if check is None or check.retcode not in (0, terminal.TRADE_RETCODE_DONE):
            connection.execute(
                "UPDATE broker_order_keys SET state='rejected',updated_at_ms=? WHERE broker_id=? AND account_id=? AND client_order_id=?",
                (now_ms(), broker_id, str(account_id), client_id),
            )
            connection.commit()
            connection.close()
            raise ValueError("MT5 order_check rejected the order")
        result = terminal.order_send(request)
        if result is None:
            connection.close()
            raise RuntimeError("MT5 order_send returned no result; idempotency record retained for reconciliation")
        if result.retcode not in (terminal.TRADE_RETCODE_DONE, terminal.TRADE_RETCODE_PLACED, terminal.TRADE_RETCODE_DONE_PARTIAL):
            connection.execute(
                "UPDATE broker_order_keys SET state='rejected',ticket=?,updated_at_ms=? WHERE broker_id=? AND account_id=? AND client_order_id=?",
                (str(result.order or ""), now_ms(), broker_id, str(account_id), client_id),
            )
            connection.commit()
            connection.close()
            raise ValueError("broker rejected order with retcode " + str(result.retcode))
        ticket = result.order or result.deal
        if not ticket:
            connection.close()
            raise RuntimeError("MT5 accepted an order without returning a ticket; idempotency record retained for reconciliation")
        receipt = _receipt(broker_id, account_id, client_id, ticket, "accepted", result.retcode)
        connection.execute(
            "UPDATE broker_order_keys SET state='accepted',ticket=?,receipt_json=?,updated_at_ms=? WHERE broker_id=? AND account_id=? AND client_order_id=?",
            (str(ticket), json.dumps(receipt), now_ms(), broker_id, str(account_id), client_id),
        )
        connection.commit()
        connection.close()
        return receipt


def order_by_client_id(broker_id: str, account_id: str, client_id: str):
    connection = db()
    row = connection.execute(
        "SELECT state,ticket,receipt_json,broker_comment FROM broker_order_keys WHERE broker_id=? AND account_id=? AND client_order_id=?",
        (broker_id, str(account_id), client_id),
    ).fetchone()
    connection.close()
    if not row:
        raise LookupError("client order ID was not submitted through this bridge")
    state, ticket, receipt_json, comment = row
    if receipt_json:
        return json.loads(receipt_json)
    if state == "rejected":
        raise LookupError("client order ID was rejected before an order was accepted")
    terminal, _ = account_for(broker_id, account_id)
    found = _find_by_comment(terminal, comment)
    if found:
        receipt = _receipt(broker_id, account_id, client_id, found.ticket, "accepted", found.state)
        connection = db()
        connection.execute(
            "UPDATE broker_order_keys SET state='accepted',ticket=?,receipt_json=?,updated_at_ms=? WHERE broker_id=? AND account_id=? AND client_order_id=?",
            (str(found.ticket), json.dumps(receipt), now_ms(), broker_id, str(account_id), client_id),
        )
        connection.commit()
        connection.close()
        return receipt
    raise RuntimeError("submission outcome remains unknown; no automatic retry is permitted")


def _client_id_for_ticket(broker_id: str, account_id: str, ticket: str) -> str:
    connection = db()
    row = connection.execute(
        "SELECT client_order_id FROM broker_order_keys WHERE broker_id=? AND account_id=? AND ticket=?",
        (broker_id, str(account_id), str(ticket)),
    ).fetchone()
    connection.close()
    if not row:
        raise LookupError("order ticket was not created through this Qoin bridge")
    return row[0]


def order_state_name(terminal, order):
    if order.state == terminal.ORDER_STATE_FILLED:
        return "filled"
    if order.state in (terminal.ORDER_STATE_CANCELED, terminal.ORDER_STATE_EXPIRED):
        return "cancelled"
    if order.state == terminal.ORDER_STATE_PARTIAL:
        return "partially_filled"
    if order.state == terminal.ORDER_STATE_REJECTED:
        return "rejected"
    return "accepted"


def order_status(broker_id: str, account_id: str, ticket: str):
    client_id = _client_id_for_ticket(broker_id, account_id, ticket)
    terminal, _ = account_for(broker_id, account_id)
    active = terminal.orders_get(ticket=int(ticket))
    if active:
        order = active[0]
        return _receipt(broker_id, account_id, client_id, ticket, "accepted", order.state)
    history = terminal.history_orders_get(datetime.now(timezone.utc)-timedelta(days=90), datetime.now(timezone.utc))
    if history:
        for order in history:
            if str(order.ticket) == str(ticket):
                if order.state == terminal.ORDER_STATE_FILLED:
                    status = "filled"
                elif order.state in (terminal.ORDER_STATE_CANCELED, terminal.ORDER_STATE_EXPIRED):
                    status = "cancelled"
                elif order.state == terminal.ORDER_STATE_PARTIAL:
                    status = "partially_filled"
                elif order.state == terminal.ORDER_STATE_REJECTED:
                    status = "rejected"
                else:
                    status = "accepted"
                return _receipt(broker_id, account_id, client_id, ticket, status, order.state)
    raise LookupError("broker order not found in active or retained history")


def cancel_order(broker_id: str, account_id: str, ticket: str):
    client_id = _client_id_for_ticket(broker_id, account_id, ticket)
    terminal, _ = account_for(broker_id, account_id)
    result = terminal.order_send({"action":terminal.TRADE_ACTION_REMOVE,"order":int(ticket)})
    if result is None or result.retcode != terminal.TRADE_RETCODE_DONE:
        raise RuntimeError("MT5 cancellation was not confirmed")
    receipt = _receipt(broker_id, account_id, client_id, ticket, "cancel_requested", result.retcode)
    connection = db()
    connection.execute(
        "UPDATE broker_order_keys SET state='cancelled',receipt_json=?,updated_at_ms=? WHERE broker_id=? AND account_id=? AND client_order_id=?",
        (json.dumps(receipt), now_ms(), broker_id, str(account_id), client_id),
    )
    connection.commit()
    connection.close()
    return receipt


def normalize_book_rows(rows, buy_type: int, sell_type: int):
    bids, asks = [], []
    for row in rows or []:
        volume = float(getattr(row, "volume_real", 0) or getattr(row, "volume", 0) or 0)
        price = float(getattr(row, "price", 0) or 0)
        if price <= 0 or volume <= 0:
            continue
        if int(row.type) == buy_type:
            bids.append([price, volume])
        elif int(row.type) == sell_type:
            asks.append([price, volume])
    bids.sort(key=lambda level: level[0], reverse=True)
    asks.sort(key=lambda level: level[0])
    return bids[:20], asks[:20]


def market_depth(broker_id: str, account_id: str, symbol: str):
    terminal, _ = account_for(broker_id, account_id)
    symbol_for(terminal, symbol)
    if not terminal.market_book_add(symbol):
        return {"supported": False, "symbol": symbol, "bids": [], "asks": [], "observed_at_ms": now_ms()}
    try:
        rows = terminal.market_book_get(symbol)
        if rows is None:
            return {"supported": False, "symbol": symbol, "bids": [], "asks": [], "observed_at_ms": now_ms()}
        bids, asks = normalize_book_rows(rows, terminal.BOOK_TYPE_BUY, terminal.BOOK_TYPE_SELL)
        return {"supported": bool(bids and asks), "symbol": symbol, "bids": bids, "asks": asks,
                "observed_at_ms": now_ms()}
    finally:
        terminal.market_book_release(symbol)


def historical_ticks(broker_id: str, account_id: str, symbol: str,
                     start_ms: int, end_ms: int, limit: int = 5000):
    terminal, _ = account_for(broker_id, account_id)
    symbol_for(terminal, symbol)
    if start_ms <= 0 or end_ms <= start_ms or end_ms - start_ms > 7 * 24 * 60 * 60 * 1000:
        raise ValueError("MT5 tick history range must be positive and no longer than seven days")
    if limit < 1 or limit > 5000:
        raise ValueError("MT5 tick history limit must be between 1 and 5000")
    rows = terminal.copy_ticks_range(
        symbol,
        datetime.fromtimestamp(start_ms / 1000, timezone.utc),
        datetime.fromtimestamp(end_ms / 1000, timezone.utc),
        terminal.COPY_TICKS_ALL,
    )
    if rows is None:
        raise RuntimeError("MT5 historical tick query failed")
    if len(rows) > limit:
        raise ValueError("MT5 tick range exceeds the requested row limit; split the time range")
    ticks = []
    for row in rows:
        ticks.append({
            "time_msc": int(row["time_msc"]),
            "bid": float(row["bid"]),
            "ask": float(row["ask"]),
            "last": float(row["last"]),
            "volume": float(row["volume"]),
            "volume_real": float(row["volume_real"]),
            "flags": int(row["flags"]),
            "side": "buy" if int(row["flags"]) & int(getattr(terminal, "TICK_FLAG_BUY", 0)) else
                    "sell" if int(row["flags"]) & int(getattr(terminal, "TICK_FLAG_SELL", 0)) else None,
        })
    return {"symbol": symbol, "from_ms": start_ms, "to_ms": end_ms, "count": len(ticks), "ticks": ticks}


def candles(broker_id: str, account_id: str, symbol: str, timeframe: str, start_ms: int, end_ms: int):
    terminal, _ = account_for(broker_id, account_id)
    symbol_for(terminal, symbol)
    tf_map = {
        "M1": terminal.TIMEFRAME_M1, "M5": terminal.TIMEFRAME_M5, "M15": terminal.TIMEFRAME_M15,
        "M30": terminal.TIMEFRAME_M30, "H1": terminal.TIMEFRAME_H1, "H4": terminal.TIMEFRAME_H4,
        "D1": terminal.TIMEFRAME_D1, "W1": terminal.TIMEFRAME_W1, "MN1": terminal.TIMEFRAME_MN1,
    }
    if timeframe not in tf_map or start_ms <= 0 or end_ms <= start_ms:
        raise ValueError("invalid MT5 candle range or timeframe")
    rates = terminal.copy_rates_range(symbol, tf_map[timeframe],
        datetime.fromtimestamp(start_ms / 1000, timezone.utc),
        datetime.fromtimestamp(end_ms / 1000, timezone.utc))
    if rates is None:
        raise RuntimeError("MT5 historical candle query failed")
    return [{"time_ms":int(row["time"])*1000,"open":float(row["open"]),"high":float(row["high"]),
             "low":float(row["low"]),"close":float(row["close"]),"volume":float(row["tick_volume"])}
            for row in rates]


class Handler(BaseHTTPRequestHandler):
    server_version = "QoinMT5Bridge/1.0"

    def log_message(self, fmt, *args):
        # Avoid logging query strings, authorization headers or order bodies.
        print("qoin-mt5-bridge", self.command, self.path.split("?")[0], fmt % args)

    def send_json(self, status: int, payload):
        body = json.dumps(payload, separators=(",", ":"), default=str).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def authorize(self):
        supplied = self.headers.get("Authorization", "")
        expected = "Bearer " + TOKEN
        if not TOKEN or not hmac.compare_digest(supplied, expected):
            self.send_json(401, {"error":"unauthorized"})
            return False
        return True

    def read_json(self):
        length = int(self.headers.get("Content-Length", "0"))
        if length < 0 or length > MAX_BODY:
            raise ValueError("request body exceeds limit")
        raw = self.rfile.read(length) if length else b"{}"
        value = json.loads(raw)
        if not isinstance(value, dict):
            raise ValueError("JSON request must be an object")
        return value

    def dispatch(self):
        if not self.authorize():
            return
        parsed = urlparse(self.path)
        parts = [unquote(part) for part in parsed.path.split("/") if part]
        try:
            if parts == ["health"] and self.command == "GET":
                if mt5 is None:
                    self.send_json(503, {"service":"qoin-mt5-bridge","mt5_package":False,"ready":False})
                    return
                terminal = require_terminal()
                terminal_info = terminal.terminal_info()
                account = terminal.account_info()
                ready = bool(terminal_info and terminal_info.connected and account)
                self.send_json(200 if ready else 503, {
                    "service":"qoin-mt5-bridge","mt5_package":True,"ready":ready,
                    "terminal_connected":bool(terminal_info and terminal_info.connected),
                    "active_account_id":str(account.login) if account else None,
                    "server":account.server if account else None
                })
                return
            if len(parts) < 4 or parts[0:2] != ["v1","accounts"]:
                self.send_json(404, {"error":"not_found"}); return
            account_id = parts[2]
            broker_id = self.headers.get("X-Qoin-Broker-ID", "").strip().lower()
            if broker_id not in ("hfm","xm","fxpesa","fxtm"):
                self.send_json(403, {"error":"unsupported_broker"}); return
            if parts[3] == "snapshot" and self.command == "GET":
                result = snapshot(broker_id, account_id)
            elif parts[3] == "symbols" and self.command == "GET":
                terminal, _ = account_for(broker_id, account_id)
                result = [item.name for item in (terminal.symbols_get() or [])]
            elif len(parts) >= 6 and parts[3] == "instruments":
                symbol = parts[4]
                if parts[5] == "spec" and self.command == "GET":
                    result = instrument_spec(broker_id, account_id, symbol)
                elif parts[5] == "quote" and self.command == "GET":
                    result = quote(broker_id, account_id, symbol)
                elif parts[5] == "tick" and self.command == "GET":
                    result = latest_tick(broker_id, account_id, symbol)
                elif parts[5] == "candles" and self.command == "GET":
                    q = parse_qs(parsed.query)
                    result = candles(broker_id, account_id, symbol, q.get("timeframe",["M1"])[0],
                        int(q.get("from_ms",["0"])[0]), int(q.get("to_ms",["0"])[0]))
                elif parts[5] == "depth" and self.command == "GET":
                    result = market_depth(broker_id, account_id, symbol)
                elif parts[5] == "ticks" and self.command == "GET":
                    q = parse_qs(parsed.query)
                    result = historical_ticks(broker_id, account_id, symbol,
                        int(q.get("from_ms",["0"])[0]), int(q.get("to_ms",["0"])[0]),
                        int(q.get("limit",["5000"])[0]))
                else:
                    self.send_json(404, {"error":"not_found"}); return
            elif parts[3] == "margin" and self.command == "POST":
                result = order_margin(broker_id, account_id, self.read_json())
            elif parts[3] == "orders" and self.command == "POST":
                result = submit_order(broker_id, account_id, self.read_json())
            elif len(parts) == 5 and parts[3] == "orders" and parts[4] == "by-client-id" and self.command == "GET":
                self.send_json(400, {"error":"client_order_id_required"}); return
            elif len(parts) == 6 and parts[3:5] == ["orders","by-client-id"] and self.command == "GET":
                result = order_by_client_id(broker_id, account_id, parts[5])
            elif len(parts) == 5 and parts[3] == "orders" and self.command == "GET":
                result = order_status(broker_id, account_id, parts[4])
            elif len(parts) == 5 and parts[3] == "orders" and self.command == "DELETE":
                result = cancel_order(broker_id, account_id, parts[4])
            else:
                self.send_json(404, {"error":"not_found"}); return
            self.send_json(200, result)
        except PermissionError as error:
            self.send_json(403, {"error":str(error)})
        except LookupError as error:
            self.send_json(404, {"error":str(error)})
        except ValueError as error:
            self.send_json(400, {"error":str(error)})
        except Exception as error:
            self.send_json(503, {"error":str(error)})

    do_GET = dispatch
    do_POST = dispatch
    do_DELETE = dispatch


def main():
    if len(TOKEN) < 32:
        raise SystemExit("QOIN_MT5_BRIDGE_TOKEN must be a random secret of at least 32 characters")
    if HOST not in ("127.0.0.1", "::1", "localhost"):
        cert = os.getenv("QOIN_MT5_BRIDGE_TLS_CERT")
        key = os.getenv("QOIN_MT5_BRIDGE_TLS_KEY")
        if not cert or not key:
            raise SystemExit("non-loopback bridge binding requires TLS certificate and key")
    server = ThreadingHTTPServer((HOST, PORT), Handler)
    if HOST not in ("127.0.0.1", "::1", "localhost"):
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(os.environ["QOIN_MT5_BRIDGE_TLS_CERT"], os.environ["QOIN_MT5_BRIDGE_TLS_KEY"])
        server.socket = context.wrap_socket(server.socket, server_side=True)
    print(f"Qoin MT5 bridge listening on {HOST}:{PORT}")
    server.serve_forever()


if __name__ == "__main__":
    main()
