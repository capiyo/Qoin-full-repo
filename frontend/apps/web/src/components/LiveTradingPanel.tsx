import { useEffect, useMemo, useState } from "react";
import {
  getQoinBrokerAccounts,
  getQoinBrokerReadiness,
  submitQoinOrder,
  type QoinBrokerAccount,
  type QoinBrokerReadiness,
} from "@qoin/core";

type Props = { symbol: string; lastPrice?: number | null };

export default function LiveTradingPanel({ symbol, lastPrice }: Props) {
  const [accounts, setAccounts] = useState<QoinBrokerAccount[]>([]);
  const [selectedAccount, setSelectedAccount] = useState("");
  const [readiness, setReadiness] = useState<QoinBrokerReadiness | null>(null);
  const [side, setSide] = useState<"buy" | "sell">("buy");
  const [quantity, setQuantity] = useState("0.01");
  const [stop, setStop] = useState("");
  const [loading, setLoading] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [message, setMessage] = useState("");

  const account = useMemo(() => accounts.find(item => item.account_id === selectedAccount) ?? null, [accounts, selectedAccount]);

  useEffect(() => {
    let active = true;
    setLoading(true);
    getQoinBrokerAccounts().then(result => {
      if (!active) return;
      const eligible = result.items.filter(item => item.status === "active" && item.trading_enabled);
      setAccounts(eligible);
      setSelectedAccount(current => eligible.some(item => item.account_id === current) ? current : eligible[0]?.account_id ?? "");
    }).catch(error => {
      if (active) setMessage(error instanceof Error ? error.message : "Could not load connected broker accounts.");
    }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, []);

  useEffect(() => {
    let active = true;
    setReadiness(null);
    if (!account) return () => { active = false; };
    getQoinBrokerReadiness([account.broker_id]).then(result => {
      if (active) setReadiness(result);
    }).catch(error => {
      if (active) setMessage(error instanceof Error ? error.message : "Broker readiness check failed.");
    });
    return () => { active = false; };
  }, [account?.broker_id, account?.account_id]);

  const ready = Boolean(readiness?.can_submit && readiness.dispatch_enabled &&
    readiness.items.some(item => item.id === account?.broker_id && item.execution_ready));

  async function commitOrder() {
    if (!account || !ready || submitting) return;
    const amount = Number(quantity), stopPrice = Number(stop);
    if (!Number.isFinite(amount) || amount <= 0 || !Number.isFinite(stopPrice) || stopPrice <= 0) {
      setMessage("Enter a positive quantity and protective stop price.");
      return;
    }
    if (lastPrice != null && Number.isFinite(lastPrice) &&
      ((side === "buy" && stopPrice >= lastPrice) || (side === "sell" && stopPrice <= lastPrice))) {
      setMessage(side === "buy" ? "A buy protective stop must be below the current price." : "A sell protective stop must be above the current price.");
      return;
    }
    setSubmitting(true);
    setMessage("");
    const clientOrderId = typeof crypto !== "undefined" && "randomUUID" in crypto
      ? crypto.randomUUID()
      : "qoin-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2);
    try {
      const receipt = await submitQoinOrder({
        broker_id: account.broker_id,
        order: {
          client_order_id: clientOrderId,
          account_id: account.account_id,
          instrument_id: symbol,
          side,
          order_type: "market",
          quantity: String(amount),
          reduce_only: false,
        },
        preflight: { protective_stop_price: String(stopPrice) },
      });
      setMessage("Broker acknowledged order " + receipt.broker_receipt.broker_order_id +
        " · " + receipt.broker_receipt.status + ". Reconcile the order for subsequent fills.");
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "Order was not confirmed. Check reconciliation before retrying.");
    } finally {
      setSubmitting(false);
    }
  }

  return <section className="qoin-live-trading-panel" aria-label="Live trading">
    <div className="qoin-live-trading-heading">
      <div><strong>Live trading</strong><small>Broker-routed · risk checked · explicit commit</small></div>
      <span className={ready ? "qoin-live-status is-ready" : "qoin-live-status"}>{ready ? "READY" : "NOT READY"}</span>
    </div>
    {loading ? <p>Loading connected accounts…</p> : accounts.length === 0
      ? <p>No active trading-enabled broker account is linked to this Qoin profile.</p>
      : <>
        <label>Broker account<select value={selectedAccount} onChange={event => setSelectedAccount(event.target.value)}>
          {accounts.map(item => <option key={item.broker_id + ":" + item.account_id} value={item.account_id}>
            {item.account_name} · {item.broker_id.toUpperCase()} · {item.account_type}
          </option>)}
        </select></label>
        <div className="qoin-live-order-grid">
          <label>Side<select value={side} onChange={event => setSide(event.target.value as "buy" | "sell")}>
            <option value="buy">Buy</option><option value="sell">Sell</option>
          </select></label>
          <label>Quantity<input inputMode="decimal" value={quantity} onChange={event => setQuantity(event.target.value)} /></label>
          <label>Protective stop<input inputMode="decimal" value={stop} onChange={event => setStop(event.target.value)} placeholder="Required" /></label>
        </div>
        {lastPrice != null ? <small>Latest displayed price: {lastPrice}</small> : <small>Price and instrument rules are re-checked by the broker adapter before dispatch.</small>}
        {readiness?.blockers?.length ? <ul>{readiness.blockers.map((blocker, index) => <li key={index}>{blocker}</li>)}</ul> : null}
        <button type="button" disabled={!ready || submitting || !account} onClick={commitOrder}>
          {submitting ? "Submitting…" : "Commit trade"}
        </button>
      </>}
    {message ? <p role="status">{message}</p> : null}
    <small>Submitting creates a real broker order. Payment or subscription status never bypasses risk checks. If acknowledgement is uncertain, reconcile before retrying.</small>
  </section>;
}
