import { useEffect, useMemo, useState } from "react";
import {
  getQoinBrokerAccounts,
  getQoinBrokerReadiness,
  submitQoinOrder,
  reconcileQoinOrder,
  type QoinBrokerAccount,
  type QoinBrokerOrderReceipt,
  type QoinBrokerReadiness,
} from "@qoin/core";
import "./LiveTradingPanel.css";

type Props = { symbol: string; name: string };

function clientOrderId(): string {
  if (typeof crypto !== "undefined" && "randomUUID" in crypto) return crypto.randomUUID();
  return "qoin-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2);
}

export default function LiveTradingPanel({ symbol, name }: Props) {
  const [open, setOpen] = useState(false);
  const [accounts, setAccounts] = useState<QoinBrokerAccount[]>([]);
  const [accountKey, setAccountKey] = useState("");
  const [readiness, setReadiness] = useState<QoinBrokerReadiness | null>(null);
  const [side, setSide] = useState<"buy" | "sell">("buy");
  const [quantity, setQuantity] = useState("0.01");
  const [protectiveStop, setProtectiveStop] = useState("");
  const [review, setReview] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [receipt, setReceipt] = useState<QoinBrokerOrderReceipt | null>(null);
  const [lastClientOrderId, setLastClientOrderId] = useState("");
  const [reconciledReceipt, setReconciledReceipt] = useState<QoinBrokerOrderReceipt["broker_receipt"] | null>(null);
  const [reconcileBusy, setReconcileBusy] = useState(false);
  const [loadingAccounts, setLoadingAccounts] = useState(false);

  useEffect(() => {
    if (!open || accounts.length) return;
    let active = true;
    setLoadingAccounts(true);
    getQoinBrokerAccounts()
      .then((result) => {
        if (!active) return;
        setAccounts(result.items);
        const firstLive = result.items.find((item) => item.account_type === "live");
        if (firstLive) setAccountKey(firstLive.broker_id + ":" + firstLive.account_id);
      })
      .catch((reason) => {
        if (active) setError(reason instanceof Error ? reason.message : "Broker accounts could not be loaded.");
      })
      .finally(() => { if (active) setLoadingAccounts(false); });
    return () => { active = false; };
  }, [open, accounts.length]);

  const selectedAccount = useMemo(
    () => accounts.find((item) => item.broker_id + ":" + item.account_id === accountKey) ?? null,
    [accounts, accountKey],
  );

  useEffect(() => {
    if (!open || !selectedAccount) { setReadiness(null); return; }
    let active = true;
    setReadiness(null);
    getQoinBrokerReadiness([selectedAccount.broker_id])
      .then((result) => { if (active) setReadiness(result); })
      .catch((reason) => {
        if (active) setError(reason instanceof Error ? reason.message : "Live account readiness could not be checked.");
      });
    return () => { active = false; };
  }, [open, selectedAccount?.broker_id, selectedAccount?.account_id]);

  const quantityValue = Number(quantity);
  const stopValue = Number(protectiveStop);
  const canReview = Boolean(
    selectedAccount
    && selectedAccount.account_type === "live"
    && selectedAccount.status === "active"
    && selectedAccount.trading_enabled
    && readiness?.can_submit
    && readiness.dispatch_enabled
    && Number.isFinite(quantityValue) && quantityValue > 0
    && Number.isFinite(stopValue) && stopValue > 0
    && !busy,
  );

  async function commitOrder() {
    if (!selectedAccount || !canReview) return;
    setBusy(true);
    setError("");
    setReceipt(null);
    setReconciledReceipt(null);
    const orderId = clientOrderId();
    setLastClientOrderId(orderId);
    try {
      const result = await submitQoinOrder({
        broker_id: selectedAccount.broker_id,
        order: {
          client_order_id: orderId,
          account_id: selectedAccount.account_id,
          instrument_id: symbol,
          side,
          order_type: "market",
          quantity: quantity.trim(),
          limit_price: null,
          stop_price: null,
          time_in_force: "GTC",
          reduce_only: false,
        },
        preflight: { protective_stop_price: protectiveStop.trim() },
      });
      setReceipt(result);
      setReview(false);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "The broker did not accept the order.");
    } finally {
      setBusy(false);
    }
  }

  async function reconcileOrder() {
    if (!lastClientOrderId || reconcileBusy) return;
    setReconcileBusy(true);
    setError("");
    try {
      const result = await reconcileQoinOrder(lastClientOrderId);
      setReconciledReceipt(result);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "The broker order could not be reconciled.");
    } finally {
      setReconcileBusy(false);
    }
  }

  return <section className="qoin-live-trading" aria-label="Live broker trading">
    <div className="qoin-live-trading-heading">
      <div><p className="eyebrow">REAL-MONEY EXECUTION</p><h3>Live trading · {name}</h3><p>Orders go to your mapped broker account, not the Qoin M-Pesa wallet.</p></div>
      <button type="button" onClick={() => { setOpen(value => !value); setReview(false); setError(""); }} aria-expanded={open}>{open ? "Close" : "Go live"}</button>
    </div>
    {open ? <div className="qoin-live-trading-body">
      {loadingAccounts ? <p>Loading your mapped broker accounts…</p> : accounts.length === 0 ? <p>No broker accounts are mapped to this Qoin user yet. An operator must verify and map a live account before orders can be sent.</p> : <>
        <label>Broker account
          <select value={accountKey} onChange={(event) => { setAccountKey(event.target.value); setReview(false); setReceipt(null); }}>
            {accounts.map((account) => <option key={account.broker_id + ":" + account.account_id} value={account.broker_id + ":" + account.account_id}>
              {account.account_name} · {account.broker_id.toUpperCase()} · {account.account_type.toUpperCase()}
            </option>)}
          </select>
        </label>
        {selectedAccount ? <p className="qoin-live-account-state">{selectedAccount.status} · {selectedAccount.trading_enabled ? "account trading permission enabled" : "account trading permission locked"}</p> : null}
        <div className="qoin-live-order-fields">
          <div className="qoin-live-side-switch" role="group" aria-label="Order side">
            <button type="button" aria-pressed={side === "buy"} className={side === "buy" ? "active" : ""} onClick={() => { setSide("buy"); setReview(false); }}>BUY</button>
            <button type="button" aria-pressed={side === "sell"} className={side === "sell" ? "active" : ""} onClick={() => { setSide("sell"); setReview(false); }}>SELL</button>
          </div>
          <label>Quantity<input inputMode="decimal" value={quantity} onChange={(event) => { setQuantity(event.target.value); setReview(false); }} /></label>
          <label>Protective stop price<input inputMode="decimal" value={protectiveStop} onChange={(event) => { setProtectiveStop(event.target.value); setReview(false); }} placeholder="Required for a new position" /></label>
        </div>
        {readiness ? <div className={readiness.can_submit ? "qoin-live-readiness ready" : "qoin-live-readiness blocked"}>
          <strong>{readiness.can_submit ? "Live account ready" : "Live execution blocked"}</strong>
          {readiness.blockers.map((item) => <small key={item}>{item}</small>)}
        </div> : <p>Checking provider account, adapter and operator release gates…</p>}
        {review ? <div className="qoin-live-order-review">
          <strong>Review before sending</strong>
          <span>{side.toUpperCase()} {quantity} {symbol}</span>
          <span>{selectedAccount?.account_name} · Market order</span>
          <span>Attached protective stop: {protectiveStop}</span>
          <p>This submits a real-money order to the selected broker. Qoin will run server-side quote, margin, instrument and risk checks first.</p>
          <button type="button" disabled={!canReview || busy} onClick={() => void commitOrder()}>{busy ? "Submitting…" : "Confirm & submit live order"}</button>
        </div> : <button className="qoin-live-review-button" type="button" disabled={!canReview} onClick={() => setReview(true)}>Review live order</button>}
      </>}
      {error ? <p className="qoin-live-error" role="alert">{error}</p> : null}
      {error.toLowerCase().includes("reconcil") && lastClientOrderId ? <button type="button" className="qoin-live-review-button" disabled={reconcileBusy} onClick={() => void reconcileOrder()}>{reconcileBusy ? "Checking broker…" : "Reconcile existing order"}</button> : null}
      {receipt ? <div className="qoin-live-receipt" role="status"><strong>Broker acknowledgement received</strong><span>{receipt.broker_receipt.status} · {receipt.broker_receipt.broker_order_id}</span><small>Risk-checked notional: {receipt.risk.notional_account_currency} · Maximum loss at stop: {receipt.risk.maximum_loss_account_currency}</small></div> : null}
      {reconciledReceipt ? <div className="qoin-live-receipt" role="status"><strong>Broker order reconciled</strong><span>{reconciledReceipt.status} · {reconciledReceipt.broker_order_id}</span></div> : null}
    </div> : null}
  </section>;
}
