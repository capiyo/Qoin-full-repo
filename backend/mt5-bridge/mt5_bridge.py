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
ACCOUNT_MAP = json.loads(os.getenv("QOIN_MT5_ACCOUNT_MAP", "{}") or "{}")
SERVER_MAP = json.loads(os.getenv("QOIN_MT5_SERVER_MAP", "{}") or "{}")
LOCK = threading.RLock()
MAX_BODY = 1_000_000
MAGIC_BASE = 26012026
_MONGO_CLIENT = None
_ORDER_KEYS = None
_ORDER_MODIFICATION_KEYS = None

# Keep this allowlist aligned with broker_env::PROVIDERS and the Rust MT5 adapter.
# Catalogue membership alone never authorizes an account; ACCOUNT_MAP remains
# the per-host login allowlist and account_for verifies the active terminal login.
SUPPORTED_BROKERS = frozenset({
    "exness", "hfm", "xm", "fxpesa", "fxtm", "pepperstone",
    "ic_markets", "windsor", "ingot_ke", "admirals", "fp_markets",
    "ava_trade_kenya",
})


def now_ms() -> int:
    return time.time_ns() // 1_000_000


def decimal_text(value) -> str:
    return format(Decimal(str(value)), "f")


def comment_for(client_order_id: str) -> str:
    # MT5 order comments are short and broker-side truncation is common.
    return "Q" + hashlib.sha256(client_order_id.encode("utf-8")).hexdigest()[:24]


class IdempotencyConflict(RuntimeError):
    """A client order ID was reused for a different request or identity."""


def magic_for(client_order_id: str) -> int:
    digest = hashlib.sha256(client_order_id.encode("utf-8")).digest()
    suffix = int.from_bytes(digest[:4], "big")
    return ((MAGIC_BASE & 0x7FFFFFFF) << 32) | suffix


def request_fingerprint(payload: dict) -> str:
    canonical = json.dumps(payload, sort_keys=True, separators=(",", ":"), default=str)
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def _is_duplicate_key(error: Exception) -> bool:
    return getattr(error, "code", None) == 11000 or "E11000" in str(error)


def order_keys():
    """Return the majority-write MongoDB reservation collection.

    The unique client_order_id index is the cross-process reservation lock.
    If MongoDB is unavailable, order submission fails closed before order_send.
    """
    global _MONGO_CLIENT, _ORDER_KEYS
    if _ORDER_KEYS is not None:
        return _ORDER_KEYS
    uri = os.getenv("QOIN_MONGODB_URI", "").strip()
    if not uri:
        raise RuntimeError("QOIN_MONGODB_URI is required for MT5 order idempotency")
    try:
        from pymongo import ASCENDING, MongoClient
        from pymongo.write_concern import WriteConcern
    except ImportError as error:
        raise RuntimeError("pymongo is required for MongoDB-backed MT5 idempotency") from error
    client = MongoClient(uri, serverSelectionTimeoutMS=5_000, appname="QoinMT5Bridge")
    database_name = os.getenv("QOIN_MONGODB_DATABASE", "qoin").strip() or "qoin"
    collection_name = os.getenv("QOIN_MT5_IDEMPOTENCY_COLLECTION", "mt5_order_idempotency").strip()
    if not collection_name or not collection_name.replace("_", "").isalnum():
        client.close()
        raise RuntimeError("invalid QOIN_MT5_IDEMPOTENCY_COLLECTION")
    database = client[database_name]
    collection = database[collection_name].with_options(
        write_concern=WriteConcern(w="majority", j=True)
    )
    # These indexes are created before the collection is returned to any
    # submit path. A unique-key insert is the durable reservation before send.
    collection.create_index(
        [("client_order_id", ASCENDING)],
        unique=True,
        name="uq_mt5_client_order_id",
    )
    collection.create_index(
        [("broker_id", ASCENDING), ("account_id", ASCENDING), ("broker_comment", ASCENDING)],
        unique=True,
        name="uq_mt5_comment_per_account",
    )
    collection.create_index(
        [("broker_id", ASCENDING), ("account_id", ASCENDING), ("ticket", ASCENDING)],
        unique=True,
        partialFilterExpression={"ticket": {"$type": "string"}},
        name="uq_mt5_ticket_per_account",
    )
    migration_meta = database["mt5_order_idempotency_meta"].with_options(
        write_concern=WriteConcern(w="majority", j=True)
    )
    migration_marker = migration_meta.find_one({"_id": "sqlite_import_v1"})
    if not migration_marker or migration_marker.get("status") != "complete":
        client.close()
        raise RuntimeError(
            "MT5 idempotency cutover is blocked until the existing SQLite journal "
            "is imported or an empty journal is explicitly confirmed"
        )
    _MONGO_CLIENT = client
    _ORDER_KEYS = collection
    return collection


def require_terminal():
    if mt5 is None:
        raise RuntimeError("MetaTrader5 Python package is not installed on this Windows bridge host")
    terminal_path = os.getenv("QOIN_MT5_TERMINAL_PATH")
    initialized = mt5.initialize(path=terminal_path) if terminal_path else mt5.initialize()
    if not initialized:
        raise RuntimeError("MT5 terminal initialization failed; open the terminal and sign in")
    return mt5


def active_provider_ids(account):
    if account is None or not getattr(account, "server", None):
        return []
    login = str(account.login)
    server = str(account.server)
    return sorted(
        broker_id for broker_id in SUPPORTED_BROKERS
        if login in {str(value) for value in ACCOUNT_MAP.get(broker_id, [])}
        and server in {str(value) for value in SERVER_MAP.get(broker_id, [])}
    )


def account_for(broker_id: str, account_id: str):
    allowed = ACCOUNT_MAP.get(broker_id, [])
    if str(account_id) not in {str(value) for value in allowed}:
        raise PermissionError("broker account is not allowlisted on this bridge")
    expected_servers = {str(value) for value in SERVER_MAP.get(broker_id, []) if str(value).strip()}
    if not expected_servers:
        raise PermissionError("exact MT5 trade-server names are not configured for this broker")
    terminal = require_terminal()
    account = terminal.account_info()
    if account is None or str(account.login) != str(account_id):
        raise PermissionError("active MT5 terminal account does not match requested account")
    if not account.server:
        raise RuntimeError("MT5 terminal has no connected trade server")
    if str(account.server) not in expected_servers:
        raise PermissionError("active MT5 trade server does not match the configured broker server allowlist")
    matched_providers = active_provider_ids(account)
    if matched_providers != [broker_id]:
        raise PermissionError("active MT5 account/server identity is ambiguous or assigned to another broker")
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
        if info is None or tick is None:
            raise RuntimeError("MT5 could not value every open position for account exposure")
        volume = Decimal(str(position.volume))
        contract_size = Decimal(str(info.trade_contract_size))
        bid = Decimal(str(tick.bid))
        ask = Decimal(str(tick.ask))
        position_profit = Decimal(str(position.profit))
        position_swap = Decimal(str(position.swap))
        if (not all(value.is_finite() for value in
                    (volume, contract_size, bid, ask, position_profit, position_swap))
                or bid <= 0 or ask < bid or contract_size <= 0 or volume <= 0):
            raise RuntimeError("MT5 returned invalid price, contract size, volume or P&L for an open position")
        quote_to_account = conversion_rate(terminal, info.currency_profit or account.currency, account.currency)
        midpoint = (bid + ask) / 2
        gross += abs(volume * midpoint * contract_size * quote_to_account)
        unrealized += position_profit + position_swap
    # Include pending order exposure in gross exposure so queued entries cannot
    # bypass Qoin's portfolio leverage cap.
    for order in pending_orders:
        info = terminal.symbol_info(order.symbol)
        volume = getattr(order, "volume_current", 0) or getattr(order, "volume_initial", 0)
        price = getattr(order, "price_open", 0)
        if info is None or not volume or not price:
            raise RuntimeError("MT5 could not value every pending order for account exposure")
        pending_volume = Decimal(str(volume))
        pending_price = Decimal(str(price))
        contract_size = Decimal(str(info.trade_contract_size))
        if (not all(value.is_finite() for value in (pending_volume, pending_price, contract_size))
                or pending_volume <= 0 or pending_price <= 0 or contract_size <= 0):
            raise RuntimeError("MT5 returned invalid price, contract size or volume for a pending order")
        quote_to_account = conversion_rate(terminal, info.currency_profit or account.currency, account.currency)
        gross += abs(pending_volume * pending_price * contract_size * quote_to_account)
    start_of_day = datetime.now(timezone.utc).replace(hour=0, minute=0, second=0, microsecond=0)
    deals = terminal.history_deals_get(start_of_day, datetime.now(timezone.utc))
    if deals is None:
        raise RuntimeError("MT5 daily execution history query failed; realized P&L is unavailable")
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
        "balance": decimal_text(account.balance),
        "equity": decimal_text(account.equity),
        "available_margin": decimal_text(max(0.0, account.margin_free)),
        "gross_exposure": decimal_text(gross),
        "daily_realized_pnl": decimal_text(realized),
        "daily_unrealized_pnl": decimal_text(unrealized),
        "open_positions": len(positions),
        "observed_at_ms": now_ms(),
    }


def asset_class_for_symbol_path(path: str) -> str:
    normalized = (path or "").lower()
    if any(term in normalized for term in ("future", "derivative", "option", "perpetual", "swap")):
        return "derivative"
    if "commodit" in normalized or "metal" in normalized or "energy" in normalized:
        return "commodity"
    if "crypto" in normalized or "cryptocurrency" in normalized:
        return "crypto"
    if "stock" in normalized or "equity" in normalized or "etf" in normalized:
        return "equity"
    if "index" in normalized:
        return "index"
    if "forex" in normalized or "currency" in normalized or "fx" in normalized:
        return "forex"
    return "other"


def instrument_spec(broker_id: str, account_id: str, symbol: str):
    terminal, account = account_for(broker_id, account_id)
    info = symbol_for(terminal, symbol)
    path = getattr(info, "path", "") or ""
    asset_class = asset_class_for_symbol_path(path)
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
    price = float(payload.get("reference_price", 0))
    if order_type_name == "limit":
        order_type = terminal.ORDER_TYPE_BUY_LIMIT if side == "buy" else terminal.ORDER_TYPE_SELL_LIMIT
        price = float(order.get("limit_price") or 0)
    elif order_type_name == "stop":
        order_type = terminal.ORDER_TYPE_BUY_STOP if side == "buy" else terminal.ORDER_TYPE_SELL_STOP
        price = float(order.get("stop_price") or 0)
    elif order_type_name == "stop_limit":
        order_type = terminal.ORDER_TYPE_BUY_STOP_LIMIT if side == "buy" else terminal.ORDER_TYPE_SELL_STOP_LIMIT
        stop_price = float(order.get("stop_price") or 0)
        limit_price = float(order.get("limit_price") or 0)
        if stop_price <= 0 or limit_price <= 0:
            raise ValueError("stop-limit margin requires positive stop and limit prices")
        if side == "buy" and limit_price >= stop_price:
            raise ValueError("buy stop-limit execution price must be below its stop trigger")
        if side == "sell" and limit_price <= stop_price:
            raise ValueError("sell stop-limit execution price must be above its stop trigger")
        price = limit_price
    elif order_type_name == "market":
        order_type = terminal.ORDER_TYPE_BUY if side == "buy" else terminal.ORDER_TYPE_SELL
    else:
        raise ValueError("unsupported order type for margin estimation")
    volume = float(order.get("quantity", 0))
    if (not Decimal(str(price)).is_finite() or Decimal(str(price)) <= 0
            or not Decimal(str(volume)).is_finite() or Decimal(str(volume)) <= 0):
        raise ValueError("finite positive reference price and quantity are required")
    step = Decimal(str(info.volume_step))
    minimum = Decimal(str(info.volume_min))
    quantity = Decimal(str(order.get("quantity")))
    if quantity < minimum or quantity > Decimal(str(info.volume_max)) or ((quantity - minimum) / step) != ((quantity - minimum) / step).to_integral_value():
        raise ValueError("quantity is outside broker volume limits or step")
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



def order_modification_keys():
    """Majority-write idempotency journal for pending-order amendments."""
    global _ORDER_MODIFICATION_KEYS
    if _ORDER_MODIFICATION_KEYS is not None:
        return _ORDER_MODIFICATION_KEYS
    order_keys()  # Initialize and validate the shared MongoDB connection first.
    from pymongo import ASCENDING
    from pymongo.write_concern import WriteConcern
    database_name = os.getenv("QOIN_MONGODB_DATABASE", "qoin").strip() or "qoin"
    collection_name = os.getenv("QOIN_MT5_MODIFICATION_COLLECTION", "mt5_order_modifications").strip()
    if not collection_name or not collection_name.replace("_", "").isalnum():
        raise RuntimeError("invalid QOIN_MT5_MODIFICATION_COLLECTION")
    collection = _MONGO_CLIENT[database_name][collection_name].with_options(
        write_concern=WriteConcern(w="majority", j=True)
    )
    collection.create_index([("_id", ASCENDING)], unique=True, name="uq_mt5_modification_key")
    _ORDER_MODIFICATION_KEYS = collection
    return collection


def modify_order(broker_id: str, account_id: str, ticket: str, payload: dict):
    if not ticket.isdigit() or len(ticket) > 20:
        raise ValueError("invalid MT5 pending-order ticket")
    client_id = str(payload.get("idempotency_key", "")).strip()
    if not client_id or len(client_id) < 12 or len(client_id) > 128 or not all(c.isalnum() or c in "._-~" for c in client_id):
        raise ValueError("stable order-modification idempotency key is required")
    requested = {}
    for field in ("price", "stop_loss", "take_profit"):
        raw = payload.get(field)
        if raw is not None:
            value = Decimal(str(raw))
            if not value.is_finite() or value <= 0:
                raise ValueError(f"{field} must be a finite positive price")
            requested[field] = decimal_text(value)
    if not requested:
        raise ValueError("at least one pending entry price or protective level must be supplied")
    client_id_for_order = _client_id_for_ticket(broker_id, account_id, ticket)
    terminal, account = account_for(broker_id, account_id)
    if str(account.login) != str(account_id):
        raise PermissionError("MT5 order account does not match the authenticated account")
    fingerprint = request_fingerprint({
        "broker_id": broker_id, "account_id": str(account_id),
        "ticket": ticket, "levels": requested,
    })
    journal = order_modification_keys()
    reservation_id = f"{broker_id}:{account_id}:{client_id}"
    try:
        journal.insert_one({
            "_id": reservation_id, "broker_id": broker_id, "account_id": str(account_id),
            "ticket": ticket, "client_order_id": client_id_for_order,
            "fingerprint": fingerprint, "requested": requested,
            "status": "dispatching", "created_at_ms": now_ms(),
        })
    except Exception as error:
        if not _is_duplicate_key(error):
            raise RuntimeError("could not durably reserve MT5 order modification") from error
        existing = journal.find_one({"_id": reservation_id})
        if not existing or existing.get("fingerprint") != fingerprint or existing.get("ticket") != ticket:
            raise IdempotencyConflict("order modification key was reused with different parameters")
        if existing.get("status") == "acknowledged" and existing.get("receipt"):
            return existing["receipt"]
        raise RuntimeError("order modification outcome is unresolved; reconcile before retrying")
    with LOCK:
        active = terminal.orders_get(ticket=int(ticket))
        if not active or str(active[0].ticket) != ticket:
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "unknown", "updated_at_ms": now_ms()}})
            raise LookupError("pending order is no longer active; reconcile broker history")
        order = active[0]
        info = terminal.symbol_info(order.symbol)
        if info is None or Decimal(str(getattr(info, "point", 0))) <= 0:
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "unknown", "updated_at_ms": now_ms()}})
            raise RuntimeError("MT5 instrument metadata unavailable for order modification")
        current_stop_loss = Decimal(str(order.sl or 0))
        stop_loss = Decimal(requested.get("stop_loss", str(order.sl or 0)))
        take_profit = Decimal(requested.get("take_profit", str(order.tp or 0)))
        entry_price = Decimal(str(order.price_open))
        target_entry_price = Decimal(requested.get("price", str(order.price_open)))
        if order.type in (
            terminal.ORDER_TYPE_BUY_LIMIT, terminal.ORDER_TYPE_BUY_STOP,
            terminal.ORDER_TYPE_BUY_STOP_LIMIT,
        ):
            is_buy = True
        elif order.type in (
            terminal.ORDER_TYPE_SELL_LIMIT, terminal.ORDER_TYPE_SELL_STOP,
            terminal.ORDER_TYPE_SELL_STOP_LIMIT,
        ):
            is_buy = False
        else:
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "rejected", "updated_at_ms": now_ms()}})
            raise ValueError("only active MT5 pending limit/stop orders can be amended")
        point = Decimal(str(info.point))
        minimum_distance = point * Decimal(str(getattr(info, "trade_stops_level", 0)))
        tick_size = Decimal(str(getattr(info, "trade_tick_size", 0) or info.point))
        if (not point.is_finite() or point <= 0
                or not minimum_distance.is_finite() or minimum_distance < 0
                or not tick_size.is_finite() or tick_size <= 0
                or not entry_price.is_finite() or entry_price <= 0
                or not target_entry_price.is_finite() or target_entry_price <= 0
                or target_entry_price % tick_size != 0
                or any(value and (not value.is_finite() or value <= 0) for value in (stop_loss, take_profit))
                or (stop_loss and ((is_buy and stop_loss >= target_entry_price) or (not is_buy and stop_loss <= target_entry_price)
                    or abs(target_entry_price - stop_loss) < minimum_distance
                    or (current_stop_loss > 0 and ((is_buy and stop_loss < current_stop_loss)
                        or (not is_buy and stop_loss > current_stop_loss)))))
                or (take_profit and ((is_buy and take_profit <= target_entry_price) or (not is_buy and take_profit >= target_entry_price)
                    or abs(take_profit - target_entry_price) < minimum_distance))):
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "rejected", "updated_at_ms": now_ms()}})
            raise ValueError("entry and protective prices must be finite, tick-aligned, on the correct side of the pending entry, satisfy broker stop distance, and never loosen an existing stop-loss")
        is_stop_limit = order.type in (
            terminal.ORDER_TYPE_BUY_STOP_LIMIT, terminal.ORDER_TYPE_SELL_STOP_LIMIT,
        )
        stop_limit_price = Decimal(str(getattr(order, "price_stoplimit", 0) or 0))
        if is_stop_limit and (
            not stop_limit_price.is_finite() or stop_limit_price <= 0
            or stop_limit_price % tick_size != 0
            or (is_buy and stop_limit_price >= target_entry_price)
            or (not is_buy and stop_limit_price <= target_entry_price)
        ):
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "rejected", "updated_at_ms": now_ms()}})
            raise ValueError("existing stop-limit execution price is invalid relative to its trigger")

        if "price" in requested:
            tick = terminal.symbol_info_tick(order.symbol)
            if tick is None or tick.bid <= 0 or tick.ask < tick.bid:
                journal.update_one({"_id": reservation_id}, {"$set": {"status": "unknown", "updated_at_ms": now_ms()}})
                raise RuntimeError("MT5 returned no valid market quote for pending entry-price amendment")
            bid = Decimal(str(tick.bid))
            ask = Decimal(str(tick.ask))
            if not bid.is_finite() or not ask.is_finite() or bid <= 0 or ask < bid:
                journal.update_one({"_id": reservation_id}, {"$set": {"status": "unknown", "updated_at_ms": now_ms()}})
                raise RuntimeError("MT5 returned non-finite or crossed market prices for pending entry-price amendment")
            if order.type == terminal.ORDER_TYPE_BUY_LIMIT:
                valid_market_distance = target_entry_price < ask and ask - target_entry_price >= minimum_distance
            elif order.type == terminal.ORDER_TYPE_BUY_STOP:
                valid_market_distance = target_entry_price > ask and target_entry_price - ask >= minimum_distance
            elif order.type == terminal.ORDER_TYPE_SELL_LIMIT:
                valid_market_distance = target_entry_price > bid and target_entry_price - bid >= minimum_distance
            elif order.type == terminal.ORDER_TYPE_BUY_STOP_LIMIT:
                valid_market_distance = target_entry_price > ask and target_entry_price - ask >= minimum_distance
            else:
                valid_market_distance = target_entry_price < bid and bid - target_entry_price >= minimum_distance
            if not valid_market_distance:
                journal.update_one({"_id": reservation_id}, {"$set": {"status": "rejected", "updated_at_ms": now_ms()}})
                raise ValueError("new pending entry price is on the wrong side of the live market or inside broker stop distance")
        modification_request = {
            "action": terminal.TRADE_ACTION_MODIFY,
            "order": int(ticket),
            "price": float(target_entry_price),
            "sl": float(stop_loss),
            "tp": float(take_profit),
            "type_time": order.type_time,
            "expiration": order.time_expiration,
        }
        if is_stop_limit:
            modification_request["stoplimit"] = float(stop_limit_price)
        result = terminal.order_send(modification_request)
        if result is None or result.retcode != terminal.TRADE_RETCODE_DONE:
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "unknown", "updated_at_ms": now_ms()}})
            raise RuntimeError("MT5 order modification outcome is unconfirmed; reconcile before retry")
        receipt = _receipt(broker_id, account_id, client_id_for_order, ticket, "modification_acknowledged", result.retcode)
        updated = journal.update_one(
            {"_id": reservation_id, "status": "dispatching"},
            {"$set": {"status": "acknowledged", "receipt": receipt, "updated_at_ms": now_ms()}},
        )
        if updated.matched_count != 1:
            raise RuntimeError("MT5 modification acknowledged but durable journal update failed")
        return receipt


def submit_order(broker_id: str, account_id: str, payload: dict):
    terminal, _account = account_for(broker_id, account_id)
    order = payload.get("order") or {}
    client_id = str(order.get("client_order_id", "")).strip()
    if not client_id or len(client_id) > 128:
        raise ValueError("stable client_order_id is required")
    if bool(order.get("reduce_only")):
        raise ValueError("reduce_only is not supported until an explicit position ticket is supplied")
    protective_stop = payload.get("protective_stop_price")
    try:
        protective_stop_decimal = Decimal(str(protective_stop))
        quantity = Decimal(str(order.get("quantity", "0")))
    except Exception as error:
        raise ValueError("protective stop and quantity must be valid decimal values") from error
    if not protective_stop_decimal.is_finite() or protective_stop_decimal <= 0:
        raise ValueError("opening orders require a finite positive native protective stop")
    symbol = str(order.get("instrument_id", ""))
    info = symbol_for(terminal, symbol)
    try:
        minimum_volume = Decimal(str(info.volume_min))
        maximum_volume = Decimal(str(info.volume_max))
        step = Decimal(str(info.volume_step))
    except Exception as error:
        raise RuntimeError("MT5 returned invalid volume metadata") from error
    if (not quantity.is_finite() or not minimum_volume.is_finite()
            or not maximum_volume.is_finite() or not step.is_finite()
            or minimum_volume <= 0 or maximum_volume < minimum_volume
            or quantity < minimum_volume or quantity > maximum_volume
            or step <= 0):
        raise ValueError("quantity is outside finite broker volume limits")
    volume = float(quantity)
    units = quantity / step
    if units != units.to_integral_value():
        raise ValueError("quantity does not match broker volume step")
    side = order.get("side")
    if side not in ("buy", "sell"):
        raise ValueError("side must be buy or sell")
    order_type_name = str(order.get("order_type") or "market")
    stop_limit_price = None
    if order_type_name == "market":
        action = terminal.TRADE_ACTION_DEAL
        native_type = terminal.ORDER_TYPE_BUY if side == "buy" else terminal.ORDER_TYPE_SELL
        tick = terminal.symbol_info_tick(symbol)
        if tick is None:
            raise RuntimeError("no current tick for market order")
        price = tick.ask if side == "buy" else tick.bid
        if not Decimal(str(price)).is_finite() or Decimal(str(price)) <= 0:
            raise RuntimeError("MT5 returned a non-finite market execution price")
    elif order_type_name in ("limit", "stop", "stop_limit"):
        action = terminal.TRADE_ACTION_PENDING
        if order_type_name == "limit":
            native_type = terminal.ORDER_TYPE_BUY_LIMIT if side == "buy" else terminal.ORDER_TYPE_SELL_LIMIT
            price = float(order.get("limit_price") or 0)
        elif order_type_name == "stop":
            native_type = terminal.ORDER_TYPE_BUY_STOP if side == "buy" else terminal.ORDER_TYPE_SELL_STOP
            price = float(order.get("stop_price") or 0)
        else:
            native_type = terminal.ORDER_TYPE_BUY_STOP_LIMIT if side == "buy" else terminal.ORDER_TYPE_SELL_STOP_LIMIT
            price = float(order.get("stop_price") or 0)
            stop_limit_price = float(order.get("limit_price") or 0)
            if not Decimal(str(stop_limit_price)).is_finite() or stop_limit_price <= 0:
                raise ValueError("stop-limit order requires a finite positive limit execution price")
            if side == "buy" and stop_limit_price >= price:
                raise ValueError("buy stop-limit execution price must be below its stop trigger")
            if side == "sell" and stop_limit_price <= price:
                raise ValueError("sell stop-limit execution price must be above its stop trigger")
        if not Decimal(str(price)).is_finite() or price <= 0:
            raise ValueError("pending order requires a finite positive limit/stop price")
    else:
        raise ValueError("unsupported order type")

    execution_reference_price = Decimal(str(stop_limit_price if stop_limit_price is not None else price))
    point = Decimal(str(getattr(info, "point", 0) or 0))
    tick_size = Decimal(str(getattr(info, "trade_tick_size", 0) or info.point))
    minimum_stop_distance = point * Decimal(str(getattr(info, "trade_stops_level", 0) or 0))
    if (not execution_reference_price.is_finite() or execution_reference_price <= 0
            or not point.is_finite() or point <= 0
            or not tick_size.is_finite() or tick_size <= 0
            or not minimum_stop_distance.is_finite() or minimum_stop_distance < 0
            or protective_stop_decimal % tick_size != 0
            or (side == "buy" and protective_stop_decimal >= execution_reference_price)
            or (side == "sell" and protective_stop_decimal <= execution_reference_price)
            or abs(execution_reference_price - protective_stop_decimal) < minimum_stop_distance):
        raise ValueError("native protective stop must be tick-aligned, on the loss side, and outside broker stop distance")

    comment = comment_for(client_id)
    magic = magic_for(client_id)
    fingerprint = request_fingerprint(payload)
    collection = order_keys()
    normalized_account = str(account_id)
    now = now_ms()
    reservation = {
        "broker_id": broker_id,
        "account_id": normalized_account,
        "client_order_id": client_id,
        "broker_comment": comment,
        "magic": magic,
        "request_fingerprint": fingerprint,
        "request": payload,
        "state": "submitting",
        "ticket": None,
        "receipt": None,
        "created_at_ms": now,
        "updated_at_ms": now,
    }

    with LOCK:
        try:
            # Majority-acknowledged unique insert is the reservation. It must
            # complete before order_check/order_send can reach the broker.
            collection.insert_one(reservation)
        except Exception as error:
            if not _is_duplicate_key(error):
                raise RuntimeError("MongoDB could not reserve client_order_id; broker send was not attempted") from error
            existing = collection.find_one({"client_order_id": client_id})
            if existing is None:
                raise IdempotencyConflict("client order ID or broker comment conflicts with an existing reservation") from error
            if existing.get("broker_id") != broker_id or str(existing.get("account_id")) != normalized_account:
                raise IdempotencyConflict("client_order_id is already reserved for another broker account") from error
            stored_fingerprint = existing.get("request_fingerprint")
            if stored_fingerprint is not None and stored_fingerprint != fingerprint:
                raise IdempotencyConflict("client_order_id was reused with a different order request") from error
            if existing.get("receipt"):
                return existing["receipt"]
            if existing.get("state") == "rejected":
                raise ValueError("client_order_id was already rejected; use a new ID for a new request")
            found = _find_by_comment(terminal, existing.get("broker_comment", comment))
            if found:
                receipt = _receipt(
                    broker_id, account_id, client_id, found.ticket,
                    order_state_name(terminal, found), found.state,
                )
                collection.update_one(
                    {"client_order_id": client_id},
                    {"$set": {
                        "state": "accepted",
                        "ticket": str(found.ticket),
                        "receipt": receipt,
                        "updated_at_ms": now_ms(),
                    }},
                )
                return receipt
            raise RuntimeError("submission outcome is unknown; reconcile manually, never resubmit automatically") from error

        request = {
            "action": action,
            "symbol": symbol,
            "volume": volume,
            "type": native_type,
            "price": price,
            "sl": float(protective_stop),
            "deviation": 20,
            "magic": magic,
            "comment": comment,
            "type_time": terminal.ORDER_TIME_GTC,
            "type_filling": (
                terminal.ORDER_FILLING_RETURN
                if order_type_name in ("limit", "stop")
                else terminal.ORDER_FILLING_FOK
                if info.filling_mode & terminal.SYMBOL_FILLING_FOK
                else terminal.ORDER_FILLING_IOC
                if info.filling_mode & terminal.SYMBOL_FILLING_IOC
                else terminal.ORDER_FILLING_RETURN
            ),
        }
        if stop_limit_price is not None:
            request["stoplimit"] = stop_limit_price

        check = terminal.order_check(request)
        if check is None or check.retcode not in (0, terminal.TRADE_RETCODE_DONE):
            collection.update_one(
                {"client_order_id": client_id, "state": "submitting"},
                {"$set": {
                    "state": "rejected",
                    "last_error": "MT5 order_check rejected the order",
                    "updated_at_ms": now_ms(),
                }},
            )
            raise ValueError("MT5 order_check rejected the order")

        result = terminal.order_send(request)
        if result is None:
            collection.update_one(
                {"client_order_id": client_id, "state": "submitting"},
                {"$set": {"state": "unknown", "updated_at_ms": now_ms()}},
            )
            raise RuntimeError("MT5 order_send returned no result; reservation retained for reconciliation")
        if result.retcode not in (
            terminal.TRADE_RETCODE_DONE,
            terminal.TRADE_RETCODE_PLACED,
            terminal.TRADE_RETCODE_DONE_PARTIAL,
        ):
            collection.update_one(
                {"client_order_id": client_id, "state": "submitting"},
                {"$set": {
                    "state": "rejected",
                    "ticket": str(result.order or ""),
                    "broker_retcode": int(result.retcode),
                    "updated_at_ms": now_ms(),
                }},
            )
            raise ValueError("broker rejected order with retcode " + str(result.retcode))

        ticket = result.order or result.deal
        if not ticket:
            collection.update_one(
                {"client_order_id": client_id, "state": "submitting"},
                {"$set": {"state": "unknown", "updated_at_ms": now_ms()}},
            )
            raise RuntimeError("MT5 accepted an order without returning a ticket; reservation retained for reconciliation")
        receipt = _receipt(broker_id, account_id, client_id, ticket, "accepted", result.retcode)
        collection.update_one(
            {"client_order_id": client_id, "state": "submitting"},
            {"$set": {
                "state": "accepted",
                "ticket": str(ticket),
                "receipt": receipt,
                "broker_retcode": int(result.retcode),
                "updated_at_ms": now_ms(),
            }},
        )
        return receipt


def order_by_client_id(broker_id: str, account_id: str, client_id: str):
    collection = order_keys()
    record = collection.find_one({"client_order_id": client_id})
    if not record:
        raise LookupError("client order ID was not submitted through this bridge")
    if record.get("broker_id") != broker_id or str(record.get("account_id")) != str(account_id):
        raise LookupError("client order ID does not belong to the requested broker account")
    if record.get("receipt"):
        return record["receipt"]
    if record.get("state") == "rejected":
        raise LookupError("client order ID was rejected before an order was accepted")
    terminal, _ = account_for(broker_id, account_id)
    found = _find_by_comment(terminal, record.get("broker_comment", ""))
    if found:
        receipt = _receipt(broker_id, account_id, client_id, found.ticket, order_state_name(terminal, found), found.state)
        collection.update_one(
            {"client_order_id": client_id},
            {"$set": {
                "state": "accepted",
                "ticket": str(found.ticket),
                "receipt": receipt,
                "updated_at_ms": now_ms(),
            }},
        )
        return receipt
    raise RuntimeError("submission outcome remains unknown; no automatic retry is permitted")


def _client_id_for_ticket(broker_id: str, account_id: str, ticket: str) -> str:
    record = order_keys().find_one({
        "broker_id": broker_id,
        "account_id": str(account_id),
        "ticket": str(ticket),
    })
    if not record:
        raise LookupError("order ticket was not created through this Qoin bridge")
    return str(record.get("receipt_client_order_id") or record["client_order_id"])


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
        return _receipt(
            broker_id, account_id, client_id, ticket,
            order_state_name(terminal, order), order.state,
        )
    history = terminal.history_orders_get(datetime.now(timezone.utc)-timedelta(days=3650), datetime.now(timezone.utc))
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


def order_executions(broker_id: str, account_id: str, ticket: str, from_ms: int, to_ms: int):
    if not ticket.isdigit() or len(ticket) > 24:
        raise ValueError("invalid MT5 order ticket")
    # Execution history is only exposed for orders/position closes created by
    # this bridge, never arbitrary tickets from the same broker account.
    _client_id_for_ticket(broker_id, account_id, ticket)
    if from_ms <= 0 or to_ms <= from_ms or to_ms - from_ms > 90 * 24 * 60 * 60 * 1000:
        raise ValueError("execution report range must be positive and no longer than 90 days")
    terminal, account = account_for(broker_id, account_id)
    start = datetime.fromtimestamp(from_ms / 1000, tz=timezone.utc)
    end = datetime.fromtimestamp(to_ms / 1000, tz=timezone.utc)
    deals = terminal.history_deals_get(start, end)
    if deals is None:
        raise RuntimeError("MT5 execution history query failed")
    matching = [
        deal for deal in deals
        if str(getattr(deal, "order", "")) == str(ticket)
        and getattr(deal, "type", None) in (terminal.DEAL_TYPE_BUY, terminal.DEAL_TYPE_SELL)
    ]
    matching.sort(key=lambda deal: (
        int(getattr(deal, "time_msc", 0) or int(getattr(deal, "time", 0)) * 1000),
        int(getattr(deal, "ticket", 0)),
    ))
    cumulative = Decimal("0")
    reports = []
    for deal in matching:
        quantity = Decimal(str(deal.volume))
        price = Decimal(str(deal.price))
        if quantity <= 0 or price <= 0:
            raise RuntimeError("MT5 execution history contains an invalid fill")
        cumulative += quantity
        fee = (
            Decimal(str(getattr(deal, "commission", 0)))
            + Decimal(str(getattr(deal, "swap", 0)))
            + Decimal(str(getattr(deal, "fee", 0)))
        )
        event_time_ms = int(
            getattr(deal, "time_msc", 0) or int(getattr(deal, "time", 0)) * 1000
        )
        reports.append({
            "broker_id": broker_id,
            "account_id": str(account_id),
            "broker_order_id": str(ticket),
            "execution_id": str(getattr(deal, "ticket", "")),
            "cumulative_quantity": decimal_text(cumulative),
            "last_fill_quantity": decimal_text(quantity),
            "last_fill_price": decimal_text(price),
            "fee_amount": decimal_text(fee),
            "fee_currency": account.currency,
            "event_time_ms": event_time_ms,
        })
    return reports


def cancel_order(broker_id: str, account_id: str, ticket: str):
    if not ticket.isdigit() or len(ticket) > 20:
        raise ValueError("invalid MT5 pending-order ticket")
    client_id = _client_id_for_ticket(broker_id, account_id, ticket)
    terminal, account = account_for(broker_id, account_id)
    # Never send TRADE_ACTION_REMOVE for an arbitrary or already-filled ticket.
    # Confirm that the exact bridge-owned order is still active in this account.
    active = terminal.orders_get(ticket=int(ticket))
    if not active:
        raise LookupError("pending order is no longer active; reconcile broker history instead of retrying cancellation")
    order = active[0]
    if str(order.ticket) != ticket:
        raise LookupError("MT5 active order ticket did not match the requested order")
    if str(account.login) != str(account_id):
        raise PermissionError("MT5 active order account does not match the authenticated account")
    with LOCK:
        # Re-read immediately before dispatch to narrow the fill/cancel race.
        active = terminal.orders_get(ticket=int(ticket))
        if not active or str(active[0].ticket) != ticket:
            raise LookupError("pending order ceased to be active before cancellation; reconcile broker history")
        result = terminal.order_send({"action": terminal.TRADE_ACTION_REMOVE, "order": int(ticket)})
        if result is None or result.retcode != terminal.TRADE_RETCODE_DONE:
            raise RuntimeError("MT5 cancellation was not confirmed; reconcile broker history before retry")
        receipt = _receipt(broker_id, account_id, client_id, ticket, "cancel_requested", result.retcode)
        updated = order_keys().update_one(
            {"client_order_id": client_id, "broker_id": broker_id, "account_id": str(account_id)},
            {"$set": {
                "state": "cancelled",
                "receipt": receipt,
                "updated_at_ms": now_ms(),
            }},
        )
        if updated.matched_count != 1:
            raise RuntimeError("MT5 cancellation was confirmed but the MongoDB journal update failed")
        return receipt




def open_positions(broker_id: str, account_id: str):
    terminal, _account = account_for(broker_id, account_id)
    positions = terminal.positions_get()
    if positions is None:
        raise RuntimeError("MT5 open-position inventory query failed")
    observed_at = now_ms()
    result = []
    for position in positions:
        quantity = Decimal(str(position.volume))
        entry_price = Decimal(str(position.price_open))
        mark_price = Decimal(str(position.price_current))
        pnl = Decimal(str(position.profit)) + Decimal(str(getattr(position, "swap", 0)))
        stop_loss = Decimal(str(getattr(position, "sl", 0) or 0))
        take_profit = Decimal(str(getattr(position, "tp", 0) or 0))
        position_type = int(position.type)
        if position_type == int(terminal.POSITION_TYPE_BUY):
            side = "Buy"
        elif position_type == int(terminal.POSITION_TYPE_SELL):
            side = "Sell"
        else:
            raise RuntimeError("MT5 open-position inventory contains an unsupported position side")
        position_id = str(position.ticket)
        instrument_id = str(position.symbol).strip()
        if (not position_id.isdigit() or not instrument_id
                or not all(value.is_finite() for value in (quantity, entry_price, mark_price, pnl, stop_loss, take_profit))
                or quantity <= 0 or entry_price <= 0 or mark_price <= 0
                or stop_loss < 0 or take_profit < 0):
            raise RuntimeError("MT5 open-position inventory contains invalid identity, quantity, price or P&L")
        result.append({
            "broker_id": broker_id,
            "account_id": str(account_id),
            "position_id": position_id,
            "instrument_id": instrument_id,
            "side": side,
            "quantity": decimal_text(quantity),
            "entry_price": decimal_text(entry_price),
            "mark_price": decimal_text(mark_price),
            "unrealized_pnl": decimal_text(pnl),
            "stop_loss": decimal_text(stop_loss) if stop_loss > 0 else None,
            "take_profit": decimal_text(take_profit) if take_profit > 0 else None,
            "observed_at_ms": observed_at,
        })
    return result



def modify_position_protection(broker_id: str, account_id: str, ticket: str, payload: dict):
    if not ticket.isdigit() or len(ticket) > 20:
        raise ValueError("invalid MT5 position ticket")
    client_id = str(payload.get("idempotency_key", "")).strip()
    if not client_id or len(client_id) < 12 or len(client_id) > 128 or not all(c.isalnum() or c in "._-~" for c in client_id):
        raise ValueError("stable position-protection idempotency key is required")
    requested = {}
    for field in ("stop_loss", "take_profit"):
        raw = payload.get(field)
        if raw is not None:
            value = Decimal(str(raw))
            if not value.is_finite() or value <= 0:
                raise ValueError(f"{field} must be a finite positive price")
            requested[field] = decimal_text(value)
    if not requested:
        raise ValueError("at least one protective level must be supplied")
    terminal, account = account_for(broker_id, account_id)
    if str(account.login) != str(account_id):
        raise PermissionError("MT5 position account does not match the authenticated account")
    fingerprint = request_fingerprint({
        "broker_id": broker_id, "account_id": str(account_id),
        "position_id": ticket, "levels": requested,
    })
    journal = order_modification_keys()
    # Prefix position keys so order and position amendments cannot collide
    # inside the shared majority-write idempotency collection.
    reservation_id = f"position:{broker_id}:{account_id}:{client_id}"
    try:
        journal.insert_one({
            "_id": reservation_id, "broker_id": broker_id, "account_id": str(account_id),
            "position_id": ticket, "fingerprint": fingerprint,
            "status": "dispatching", "created_at_ms": now_ms(),
        })
    except Exception as error:
        if not _is_duplicate_key(error):
            raise RuntimeError("could not durably reserve MT5 position-protection modification") from error
        existing = journal.find_one({"_id": reservation_id})
        if not existing or existing.get("fingerprint") != fingerprint or existing.get("position_id") != ticket:
            raise IdempotencyConflict("position-protection key was reused with different parameters")
        if existing.get("status") == "acknowledged" and existing.get("receipt"):
            return existing["receipt"]
        raise RuntimeError("position-protection outcome is unresolved; reconcile position state before retrying")
    with LOCK:
        active = terminal.positions_get(ticket=int(ticket))
        if not active or str(active[0].ticket) != ticket:
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "rejected", "updated_at_ms": now_ms()}})
            raise LookupError("position is no longer open; reconcile broker position history")
        position = active[0]
        info = terminal.symbol_info(position.symbol)
        if info is None or Decimal(str(getattr(info, "point", 0))) <= 0:
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "unknown", "updated_at_ms": now_ms()}})
            raise RuntimeError("MT5 instrument metadata unavailable for position-protection modification")
        if int(position.type) == int(terminal.POSITION_TYPE_BUY):
            is_buy = True
        elif int(position.type) == int(terminal.POSITION_TYPE_SELL):
            is_buy = False
        else:
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "rejected", "updated_at_ms": now_ms()}})
            raise ValueError("unsupported MT5 position side")
        current_price = Decimal(str(position.price_current))
        current_stop = Decimal(str(position.sl or 0))
        stop_loss = Decimal(requested.get("stop_loss", str(position.sl or 0)))
        take_profit = Decimal(requested.get("take_profit", str(position.tp or 0)))
        minimum_distance = Decimal(str(info.point)) * Decimal(str(getattr(info, "trade_stops_level", 0)))
        if (not current_price.is_finite() or current_price <= 0
                or any(value and (not value.is_finite() or value <= 0) for value in (stop_loss, take_profit))
                or (stop_loss and ((is_buy and stop_loss >= current_price) or (not is_buy and stop_loss <= current_price)
                    or abs(current_price - stop_loss) < minimum_distance
                    or (current_stop > 0 and ((is_buy and stop_loss < current_stop)
                        or (not is_buy and stop_loss > current_stop)))))
                or (take_profit and ((is_buy and take_profit <= current_price) or (not is_buy and take_profit >= current_price)
                    or abs(take_profit - current_price) < minimum_distance))):
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "rejected", "updated_at_ms": now_ms()}})
            raise ValueError("position protection must be on the correct side of market, satisfy broker stop distance and never loosen an existing stop")
        result = terminal.order_send({
            "action": terminal.TRADE_ACTION_SLTP,
            "position": int(ticket),
            "symbol": position.symbol,
            "sl": float(stop_loss),
            "tp": float(take_profit),
        })
        if result is None or result.retcode != terminal.TRADE_RETCODE_DONE:
            journal.update_one({"_id": reservation_id}, {"$set": {"status": "unknown", "updated_at_ms": now_ms()}})
            raise RuntimeError("MT5 position-protection outcome is unconfirmed; reconcile before retry")
        receipt = _receipt(broker_id, account_id, client_id, ticket, "protection_acknowledged", result.retcode)
        updated = journal.update_one(
            {"_id": reservation_id, "status": "dispatching"},
            {"$set": {"status": "acknowledged", "receipt": receipt, "updated_at_ms": now_ms()}},
        )
        if updated.matched_count != 1:
            raise RuntimeError("MT5 position protection acknowledged but durable journal update failed")
        return receipt


def close_position(broker_id: str, account_id: str, ticket: str, payload: dict):
    terminal, account = account_for(broker_id, account_id)
    if not ticket.isdigit() or len(ticket) > 20:
        raise ValueError("invalid MT5 position ticket")
    client_id = str(payload.get("idempotency_key", "")).strip()
    if not client_id or len(client_id) > 128 or not all(c.isalnum() or c in "._-~" for c in client_id):
        raise ValueError("stable close idempotency key is required")
    normalized_account = str(account.login)
    requested_volume_key = "all" if payload.get("volume") is None else decimal_text(payload["volume"])
    fingerprint_payload = {
        "operation": "position_close", "broker_id": broker_id,
        "account_id": normalized_account, "position_ticket": ticket,
        "volume_request": requested_volume_key,
    }
    fingerprint = request_fingerprint(fingerprint_payload)
    collection = order_keys()
    reservation_id = "close:" + client_id
    existing = collection.find_one({"client_order_id": reservation_id})
    if existing is not None:
        if existing.get("broker_id") != broker_id or str(existing.get("account_id")) != normalized_account:
            raise IdempotencyConflict("position-close idempotency key conflicts with another broker account")
        if existing.get("request_fingerprint") != fingerprint:
            raise IdempotencyConflict("position-close idempotency key was reused with different close parameters")
        if existing.get("receipt"):
            return existing["receipt"]
        raise RuntimeError("position-close outcome is ambiguous; reconcile the position and broker history; never resubmit automatically")

    position = terminal.positions_get(ticket=int(ticket))
    if not position:
        raise LookupError("position is not open in the authenticated MT5 account")
    position = position[0]
    if str(position.ticket) != ticket:
        raise LookupError("MT5 position ticket did not match the requested position")
    info = symbol_for(terminal, position.symbol)
    open_volume = Decimal(str(position.volume))
    requested = Decimal(str(payload["volume"])) if payload.get("volume") is not None else open_volume
    step = Decimal(str(info.volume_step))
    minimum = Decimal(str(info.volume_min))
    if requested <= 0 or requested > open_volume or requested < minimum or requested % step != 0:
        raise ValueError("close volume is outside the open position or broker volume step")
    reservation = {
        "client_order_id": reservation_id,
        "broker_id": broker_id, "account_id": normalized_account,
        "operation_type": "position_close", "position_ticket": ticket,
        "receipt_client_order_id": client_id,
        "broker_comment": comment_for(reservation_id),
        "request_fingerprint": fingerprint, "requested_volume": decimal_text(requested),
        "state": "submitting", "created_at_ms": now_ms(), "updated_at_ms": now_ms(),
    }
    with LOCK:
        try:
            collection.insert_one(reservation)
        except Exception as error:
            if not _is_duplicate_key(error):
                raise RuntimeError("MongoDB could not reserve position-close idempotency key; broker close was not attempted") from error
            existing = collection.find_one({"client_order_id": reservation_id})
            if existing is None or existing.get("broker_id") != broker_id or str(existing.get("account_id")) != normalized_account:
                raise IdempotencyConflict("position-close idempotency key conflicts with another broker account") from error
            if existing.get("request_fingerprint") != fingerprint:
                raise IdempotencyConflict("position-close idempotency key was reused with different close parameters") from error
            if existing.get("receipt"):
                return existing["receipt"]
            raise RuntimeError("position-close outcome is ambiguous; reconcile the position and broker history; never resubmit automatically") from error

        tick = terminal.symbol_info_tick(position.symbol)
        if tick is None or tick.bid <= 0 or tick.ask < tick.bid:
            collection.update_one({"client_order_id": reservation_id}, {"$set": {"state": "unknown", "updated_at_ms": now_ms()}})
            raise RuntimeError("MT5 returned no valid close quote; close reservation retained")
        is_buy = int(position.type) == int(terminal.POSITION_TYPE_BUY)
        request = {
            "action": terminal.TRADE_ACTION_DEAL, "symbol": position.symbol,
            "position": int(position.ticket), "volume": float(requested),
            "type": terminal.ORDER_TYPE_SELL if is_buy else terminal.ORDER_TYPE_BUY,
            "price": float(tick.bid if is_buy else tick.ask), "deviation": 20,
            "magic": magic_for(reservation_id), "comment": comment_for(reservation_id),
            "type_time": terminal.ORDER_TIME_GTC,
            "type_filling": (
                terminal.ORDER_FILLING_FOK if info.filling_mode & terminal.SYMBOL_FILLING_FOK
                else terminal.ORDER_FILLING_IOC if info.filling_mode & terminal.SYMBOL_FILLING_IOC
                else terminal.ORDER_FILLING_RETURN
            ),
        }
        check = terminal.order_check(request)
        if check is None or check.retcode not in (0, terminal.TRADE_RETCODE_DONE):
            collection.update_one({"client_order_id": reservation_id}, {"$set": {
                "state": "rejected", "last_error": "MT5 close order_check rejected the request", "updated_at_ms": now_ms()
            }})
            raise ValueError("MT5 rejected the position-close preflight")
        result = terminal.order_send(request)
        if result is None or result.retcode not in (
            terminal.TRADE_RETCODE_DONE, terminal.TRADE_RETCODE_DONE_PARTIAL,
            terminal.TRADE_RETCODE_PLACED,
        ):
            collection.update_one({"client_order_id": reservation_id}, {"$set": {
                "state": "unknown" if result is None else "rejected",
                "broker_retcode": int(result.retcode) if result is not None else None,
                "updated_at_ms": now_ms(),
            }})
            raise RuntimeError("MT5 position-close result is ambiguous or rejected; inspect broker history before retry")
        close_ticket = result.order or result.deal
        if not close_ticket:
            collection.update_one({"client_order_id": reservation_id}, {"$set": {"state": "unknown", "updated_at_ms": now_ms()}})
            raise RuntimeError("MT5 accepted position close without a ticket; reservation retained for reconciliation")
        receipt = _receipt(
            broker_id, account_id, client_id, close_ticket,
            "partially_filled" if result.retcode == terminal.TRADE_RETCODE_DONE_PARTIAL else "accepted",
            result.retcode,
        )
        updated = collection.update_one(
            {"client_order_id": reservation_id, "state": "submitting"},
            {"$set": {"state": "partially_filled" if result.retcode == terminal.TRADE_RETCODE_DONE_PARTIAL else "accepted", "ticket": str(close_ticket), "receipt": receipt, "updated_at_ms": now_ms()}},
        )
        if updated.matched_count != 1:
            raise RuntimeError("MT5 close was accepted but MongoDB acknowledgement persistence failed; reconcile before retry")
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
                try:
                    order_keys().database.client.admin.command("ping")
                    idempotency_store_ready = True
                except Exception:
                    idempotency_store_ready = False
                active_providers = active_provider_ids(account)
                ready = bool(terminal_info and terminal_info.connected and account and idempotency_store_ready and len(active_providers) == 1)
                self.send_json(200 if ready else 503, {
                    "service":"qoin-mt5-bridge","mt5_package":True,"ready":ready,
                    "terminal_connected":bool(terminal_info and terminal_info.connected),
                    "idempotency_store_ready":idempotency_store_ready,
                    "active_account_id":str(account.login) if account else None,
                    "server":account.server if account else None,
                    "configured_provider_ids":sorted(active_providers)
                })
                return
            if len(parts) < 4 or parts[0:2] != ["v1","accounts"]:
                self.send_json(404, {"error":"not_found"}); return
            account_id = parts[2]
            broker_id = self.headers.get("X-Qoin-Broker-ID", "").strip().lower()
            if broker_id not in SUPPORTED_BROKERS:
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
            elif parts[3] == "positions" and len(parts) == 4 and self.command == "GET":
                result = open_positions(broker_id, account_id)
            elif parts[3] == "margin" and self.command == "POST":
                result = order_margin(broker_id, account_id, self.read_json())
            elif parts[3] == "orders" and self.command == "POST":
                result = submit_order(broker_id, account_id, self.read_json())
            elif len(parts) == 6 and parts[3] == "positions" and parts[5] == "close" and self.command == "POST":
                result = close_position(broker_id, account_id, parts[4], self.read_json())
            elif len(parts) == 6 and parts[3] == "positions" and parts[5] == "protection" and self.command == "POST":
                result = modify_position_protection(broker_id, account_id, parts[4], self.read_json())
            elif len(parts) == 5 and parts[3] == "orders" and parts[4] == "by-client-id" and self.command == "GET":
                self.send_json(400, {"error":"client_order_id_required"}); return
            elif len(parts) == 6 and parts[3:5] == ["orders","by-client-id"] and self.command == "GET":
                result = order_by_client_id(broker_id, account_id, parts[5])
            elif len(parts) == 6 and parts[3] == "orders" and parts[5] == "executions" and self.command == "GET":
                q = parse_qs(parsed.query)
                result = order_executions(
                    broker_id, account_id, parts[4],
                    int(q.get("from_ms", ["0"])[0]),
                    int(q.get("to_ms", ["0"])[0]),
                )
            elif len(parts) == 5 and parts[3] == "orders" and self.command == "GET":
                result = order_status(broker_id, account_id, parts[4])
            elif len(parts) == 5 and parts[3] == "orders" and self.command == "DELETE":
                result = cancel_order(broker_id, account_id, parts[4])
            elif len(parts) == 6 and parts[3] == "orders" and parts[5] == "modify" and self.command == "POST":
                result = modify_order(broker_id, account_id, parts[4], self.read_json())
            else:
                self.send_json(404, {"error":"not_found"}); return
            self.send_json(200, result)
        except PermissionError as error:
            self.send_json(403, {"error":str(error)})
        except IdempotencyConflict as error:
            self.send_json(409, {"error":str(error)})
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
