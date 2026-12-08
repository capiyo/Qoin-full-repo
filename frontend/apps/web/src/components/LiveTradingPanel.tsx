import { useEffect, useMemo, useState } from "react";
import {
  getQoinBrokerAccounts,
  getQoinBrokerReadiness,
  getQoinExnessQuote,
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
  const [quoteReady, setQuoteReady] = useState(false);
  const [quoteStatus, setQuoteStatus] = useState("");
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
        const exnessAccounts = result.items.filter((item) =>
          item.broker_id === "exness" && item.account_type === "live" &&
          item.status === "active" && item.trading_enabled
        );
        setAccounts(exnessAccounts);
        const firstLive = exnessAccounts[0];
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
    if (!open || !selectedAccount) {
      setReadiness(null); setQuoteReady(false); setQuoteStatus("");
      return;
    }
    let active = true;
    setReadiness(null);
    setQuoteReady(false);
    setQuoteStatus("Checking fresh Exness quote…");
    getQoinBrokerReadiness(["exness"])
      .then((result) => { if (active) setReadiness(result); })
      .catch((reason) => {
        if (active) setError(reason instanceof Error ? reason.message : "Live account readiness could not be checked.");
      });
    const nativeSymbol = symbol.replace(/^exness:/i, "").replace(/_EXNESS$/i, "");
    getQoinExnessQuote(selectedAccount.account_id, nativeSymbol)
      .then((quote) => {
        if (!active) return;
        setQuoteReady(true);
        setQuoteStatus("Fresh Exness quote · " + quote.bid + " / " + quote.ask);
      })
      .catch(() => {
        if (!active) return;
        setQuoteReady(false);
        setQuoteStatus("Waiting for a fresh Exness quote. The account tick stream must be enabled.");
      });
    return () => { active = false; };
  }, [open, selectedAccount?.broker_id, selectedAccount?.account_id, symbol]);

  const quantityValue = Number(quantity);
  const stopValue = Number(protectiveStop);
  const canReview = Boolean(
    selectedAccount
    && selectedAccount.account_type === "live"
    && selectedAccount.status === "active"
    && selectedAccount.trading_enabled
    && readiness?.can_submit
    && readiness.dispatch_enabled
    && readiness.items.some((item) => item.id === "exness" && item.execution_ready)
    && quoteReady
    && (!lastClientOrderId || ["confirmed", "rejected", "failed"].includes(
      reconciledReceipt?.status ?? receipt?.broker_receipt.status ?? ""
    ))
    && !error.toLowerCase().includes("reconcil")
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
        broker_id: "exness",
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
      setError((reason instanceof Error ? reason.message : "The Exness request did not return a confirmed acknowledgement.") + " Reconcile this original client order ID before attempting another trade.");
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
      if (["confirmed", "rejected", "failed"].includes(result.status)) setError("");
      else setError("The Exness operation is still pending. Reconcile again before submitting another order.");
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "The broker order could not be reconciled.");
    } finally {
      setReconcileBusy(false);
    }
  }

  return <section className="qoin-live-trading" aria-label="Live broker trading">
    <div className="qoin-live-trading-heading">
      <div><p className="eyebrow">REAL-MONEY EXECUTION</p><h3>Live trading · {name}</h3><p>Orders go to your mapped Exness trading account, not the Qoin M-Pesa wallet.</p></div>
      <button type="button" onClick={() => { setOpen(value => !value); setReview(false); setError(""); }} aria-expanded={open}>{open ? "Close" : "Go live"}</button>
    </div>
    {open ? <div className="qoin-live-trading-body">
      {loadingAccounts ? <p>Loading your mapped broker accounts…</p> : accounts.length === 0 ? <p>No active Exness live account is mapped to this Qoin user. An operator must verify and map an Exness account before orders can be sent.</p> : <>
        <label>Exness account
          <select value={accountKey} onChange={(event) => { setAccountKey(event.target.value); setReview(false); setReceipt(null); }}>
            {accounts.map((account) => <option key={account.broker_id + ":" + account.account_id} value={account.broker_id + ":" + account.account_id}>
              {account.account_name} · {account.base_currency} · {account.account_type.toUpperCase()}
            </option>)}
          </select>
        </label>
        {selectedAccount ? <p className="qoin-live-account-state">{selectedAccount.status} · {selectedAccount.trading_enabled ? "account trading permission enabled" : "account trading permission locked"}</p> : null}
        <div className="qoin-live-order-fields">
          <div className="qoin-live-side-switch" role="group" aria-label="Order side">
            <button type="button" aria-pressed={side === "buy"} className={side === "buy" ? "active" : ""} onClick={() => { setSide("buy"); setReview(false); }}>BUY</button>
            <button type="button" aria-pressed={side === "sell"} className={side === "sell" ? "active" : ""} onClick={() => { setSide("sell"); setReview(false); }}>SELL</button>
          </div>
          <label>Volume (lots)<input inputMode="decimal" value={quantity} onChange={(event) => { setQuantity(event.target.value); setReview(false); }} /></label>
          <label>Protective stop price<input inputMode="decimal" value={protectiveStop} onChange={(event) => { setProtectiveStop(event.target.value); setReview(false); }} placeholder="Required for a new position" /></label>
        </div>
        {readiness ? <div className={readiness.can_submit && quoteReady ? "qoin-live-readiness ready" : "qoin-live-readiness blocked"}>
          <strong>{readiness.can_submit && quoteReady ? "Live account ready" : "Live execution blocked"}</strong>
          {readiness.blockers.map((item) => <small key={item}>{item}</small>)}
          <small>{quoteStatus}</small>
        </div> : <p>Checking Exness account and operator release gates…</p>}
        {!quoteReady ? <p className="qoin-live-account-state">{quoteStatus || "Waiting for fresh Exness quote…"}</p> : null}
        {review ? <div className="qoin-live-order-review">
          <strong>Review before sending</strong>
          <span>{side.toUpperCase()} {quantity} {symbol}</span>
          <span>{selectedAccount?.account_name} · Market order</span>
          <span>Attached protective stop: {protectiveStop}</span>
          <p>This submits a real-money market position to Exness. Qoin will run server-side Exness quote, margin, instrument and portfolio-risk checks first.</p>
          <button type="button" disabled={!canReview || busy} onClick={() => void commitOrder()}>{busy ? "Submitting…" : "Confirm & submit live order"}</button>
        </div> : <button className="qoin-live-review-button" type="button" disabled={!canReview} onClick={() => setReview(true)}>Review live order</button>}
      </>}
      {error ? <p className="qoin-live-error" role="alert">{error}</p> : null}
      {error && lastClientOrderId ? <button type="button" className="qoin-live-review-button" disabled={reconcileBusy} onClick={() => void reconcileOrder()}>{reconcileBusy ? "Checking Exness…" : "Reconcile original order"}</button> : null}
      {receipt ? <div className="qoin-live-receipt" role="status"><strong>Exness operation acknowledged</strong><span>{receipt.broker_receipt.status} · Operation {receipt.broker_receipt.broker_order_id}</span><small>Risk-checked notional: {receipt.risk.notional_account_currency} · Maximum loss at stop: {receipt.risk.maximum_loss_account_currency}</small><button type="button" className="qoin-live-review-button" disabled={reconcileBusy} onClick={() => void reconcileOrder()}>{reconcileBusy ? "Checking Exness…" : "Check execution status"}</button></div> : null}
      {reconciledReceipt ? <div className="qoin-live-receipt" role="status"><strong>Exness operation reconciled</strong><span>{reconciledReceipt.status} · {reconciledReceipt.broker_order_id}</span></div> : null}
      <small>Only opening market positions with an attached stop-loss are supported. Pending orders, cancellation and position closing are not enabled yet.</small>
    </div> : null}
  </section>;
}
