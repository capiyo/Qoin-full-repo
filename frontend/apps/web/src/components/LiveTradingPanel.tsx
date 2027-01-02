import { useEffect, useMemo, useState } from "react";
import {
  getQoinBrokerAccounts,
  getQoinTradingSessions,
  getQoinBrokerReadiness,
  getQoinAlgorithmDecision,
  type QoinVectorDecision,
  getQoinBrokerQuote,
  getQoinForexRoutePreview,
  submitQoinOrder,
  reconcileQoinOrder,
  getQoinOrderHistory,
  getQoinBrokerPositions,
  closeQoinBrokerPosition,
  modifyQoinBrokerPositionProtection,
  getQoinPositionOperation,
  cancelQoinBrokerOrder,
  modifyQoinBrokerOrder,
  getQoinOrderOperation,
  type QoinBrokerPosition,
  type QoinBrokerOperationStatus,
  type QoinOrderHistoryItem,
  type QoinReconciledOrderReceipt,
  type QoinBrokerAccount,
  type QoinBrokerOrderReceipt,
  type QoinBrokerReadiness,
  type QoinForexRoutePreview,
  getQoinBrokerCatalogue,
  getQoinScannerState,
  getQoinKillSwitch,
  engageQoinKillSwitch,
  releaseQoinKillSwitch,
  getQoinGlobalKillSwitch,
  engageQoinGlobalKillSwitch,
  releaseQoinGlobalKillSwitch,
  type QoinBrokerCatalogue,
  type QoinScannerSnapshot,
  type QoinKillSwitchState,
  type QoinGlobalKillSwitchState,
} from "@qoin/core";
import "./LiveTradingPanel.css";
import BrokerCredentialConnect from "./BrokerCredentialConnect";
import BrokerOAuthConnect from "./BrokerOAuthConnect";

type Props = { symbol: string; name: string; assetClass: string };

function clientOrderId(): string {
  if (typeof crypto !== "undefined" && "randomUUID" in crypto) return crypto.randomUUID();
  return "qoin-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2);
}
function forexPairFor(symbol: string): string | null {
  const leaf = symbol.trim().toUpperCase().split(":").pop()?.replace(/_EXNESS$/, "") ?? "";
  const pair = leaf.replace(/[\/_]/g, "");
  return /^[A-Z]{6}$/.test(pair) && pair.slice(0, 3) !== pair.slice(3) ? pair : null;
}

function statePacedSymbolFor(symbol: string): string {
  return symbol.trim().toUpperCase().split(":").pop()?.replace(/_EXNESS$/, "") ?? "";
}

function canonicalInstrumentId(value: string): string {
  return value.trim().toUpperCase().split(":").pop()?.replace(/[^A-Z0-9]/g, "") ?? "";
}

export default function LiveTradingPanel({ symbol, name, assetClass }: Props) {
  const [open, setOpen] = useState(false);
  const [accounts, setAccounts] = useState<QoinBrokerAccount[]>([]);
  const [accountKey, setAccountKey] = useState("");
  const [readiness, setReadiness] = useState<QoinBrokerReadiness | null>(null);
  const [quoteReady, setQuoteReady] = useState(false);
  const [quoteStatus, setQuoteStatus] = useState("");
  const [liveDecision, setLiveDecision] = useState<QoinVectorDecision | null>(null);
  const [decisionLoading, setDecisionLoading] = useState(false);
  const side = liveDecision?.decision === "SELL" ? "sell" : "buy";
  const [quantity, setQuantity] = useState("0.01");
  const [protectiveStop, setProtectiveStop] = useState("");
  const [review, setReview] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [receipt, setReceipt] = useState<QoinBrokerOrderReceipt | null>(null);
  const [lastClientOrderId, setLastClientOrderId] = useState("");
  const [reconciledReceipt, setReconciledReceipt] = useState<QoinReconciledOrderReceipt | null>(null);
  const [orderHistory, setOrderHistory] = useState<QoinOrderHistoryItem[]>([]);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [historyError, setHistoryError] = useState("");
  const [historyBusyId, setHistoryBusyId] = useState("");
  const [orderOperationBusyId, setOrderOperationBusyId] = useState("");
  const [orderAmendDrafts, setOrderAmendDrafts] = useState<Record<string, { price: string; stop_loss: string; take_profit: string }>>({});
  const [reconcileBusy, setReconcileBusy] = useState(false);
  const [loadingAccounts, setLoadingAccounts] = useState(false);
  const [providerCatalogue, setProviderCatalogue] = useState<QoinBrokerCatalogue | null>(null);
  const [scannerState, setScannerState] = useState<QoinScannerSnapshot | null>(null);
  const [ownerKillSwitch, setOwnerKillSwitch] = useState<QoinKillSwitchState | null>(null);
  const [globalKillSwitch, setGlobalKillSwitch] = useState<QoinGlobalKillSwitchState | null>(null);
  const [killSwitchBusy, setKillSwitchBusy] = useState(false);
  const [statusError, setStatusError] = useState("");
  const [liveSessionStatus, setLiveSessionStatus] = useState<Awaited<ReturnType<typeof getQoinTradingSessions>> | null>(null);
  const [livePositions, setLivePositions] = useState<QoinBrokerPosition[]>([]);
  const [positionsLoading, setPositionsLoading] = useState(false);
  const [positionError, setPositionError] = useState("");
  const [positionBusyId, setPositionBusyId] = useState("");
  const [partialCloseVolumes, setPartialCloseVolumes] = useState<Record<string, string>>({});
  const [positionStopLossDrafts, setPositionStopLossDrafts] = useState<Record<string, string>>({});
  const [positionTakeProfitDrafts, setPositionTakeProfitDrafts] = useState<Record<string, string>>({});
  const [positionOperationStates, setPositionOperationStates] = useState<Record<string, string>>({});
  const [routePreview, setRoutePreview] = useState<QoinForexRoutePreview | null>(null);
  const [routeLoading, setRouteLoading] = useState(false);
  const fxPair = /^forex$/i.test(assetClass.trim()) ? forexPairFor(symbol) : null;
  const orderInstrumentId = fxPair ? "FX:" + fxPair : symbol;
  const selectedCapabilities = readiness?.account_capabilities?.find((item) =>
    item.broker_id === selectedAccount?.broker_id
    && item.account_id === selectedAccount?.account_id
    && item.instrument_id === orderInstrumentId
  )?.capabilities ?? null;
  const selectedSnapshot = readiness?.account_snapshots?.find((item) =>
    item.broker_id === selectedAccount?.broker_id && item.account_id === selectedAccount?.account_id
  ) ?? null;

  useEffect(() => {
    if (!open) return;
    let active = true;
    const refreshStatus = async () => {
      try {
        const [catalogue, scanner, ownerSwitch, globalSwitch, history, liveSessions] = await Promise.all([
          getQoinBrokerCatalogue(), getQoinScannerState(), getQoinKillSwitch(),
          getQoinGlobalKillSwitch(), getQoinOrderHistory(), getQoinTradingSessions(),
        ]);
        if (!active) return;
        setProviderCatalogue(catalogue);
        setScannerState(scanner);
        setOwnerKillSwitch(ownerSwitch);
        setGlobalKillSwitch(globalSwitch);
        setOrderHistory(history.items);
        setLiveSessionStatus(liveSessions);
        setStatusError("");
      } catch (reason) {
        if (active) setStatusError(reason instanceof Error ? reason.message : "Live execution status is unavailable.");
      }
    };
    void refreshStatus();
    const interval = window.setInterval(() => { void refreshStatus(); }, 10_000);
    return () => { active = false; window.clearInterval(interval); };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    let active = true;
    setAccounts([]); setAccountKey("");
    setLoadingAccounts(true);
    getQoinBrokerAccounts()
      .then((result) => {
        if (!active) return;
        const liveAccounts = result.items.filter((item) =>
          item.account_type === "live" && item.status === "active" && item.account_verified === true && item.provider_account_healthy === true && item.trading_enabled === true
        );
        setAccounts(liveAccounts);
      })
      .catch((reason) => {
        if (active) setError(reason instanceof Error ? reason.message : "Broker accounts could not be loaded.");
      })
      .finally(() => { if (active) setLoadingAccounts(false); });
    return () => { active = false; };
  }, [open, fxPair]);

  const selectedAccount = useMemo(
    () => accounts.find((item) => item.broker_id + ":" + item.account_id === accountKey) ?? null,
    [accounts, accountKey],
  );

  // While the live panel is open, poll the selected provider's fresh quote.
  // Provider observations remain shared market inputs; execution authority is
  // resolved only from this owner's exact account Mechanics decision record.
  useEffect(() => {
    if (!open || !selectedAccount) {
      setQuoteReady(false);
      setLiveDecision(null);
      setDecisionLoading(false);
      return;
    }
    let active = true;
    let inFlight = false;
    const refreshLiveState = async () => {
      if (inFlight) return;
      inFlight = true;
      setDecisionLoading(true);
      try {
        const quote = await getQoinBrokerQuote(
          selectedAccount.broker_id,
          selectedAccount.account_id,
          orderInstrumentId,
        );
        if (!active) return;
        if (!quote.quote_ready || !quote.quote) {
          throw new Error("Selected broker has no fresh executable quote.");
        }
        setQuoteReady(true);
        setQuoteStatus(
          "Fresh " + selectedAccount.broker_id.toUpperCase() + " quote · "
          + quote.quote.bid + " / " + quote.quote.ask
          + " · provider quote connected",
        );
        // The endpoint may also return a shared market diagnostic, but the
        // only decision used by this panel is selected from the authenticated
        // owner's exact broker/account/instrument Mechanics map.
        const response = await getQoinAlgorithmDecision(
          statePacedSymbolFor(symbol),
        );
        const accountDecision = Object.values(response.account_adaptive_decisions ?? {}).find((item) =>
          item.broker_id?.toLowerCase() === selectedAccount.broker_id.toLowerCase()
          && item.account_id === selectedAccount.account_id
          && canonicalInstrumentId(item.instrument_id ?? "") === canonicalInstrumentId(orderInstrumentId)
          && item.live_decision_authority === true
          && item.edge_execution_eligible === true
        );
        const action = accountDecision?.action?.toUpperCase();
        if (active) {
          setLiveDecision(
            accountDecision && accountDecision.decision_id && (action === "BUY" || action === "SELL")
              ? {
                  ...response,
                  decision_id: accountDecision.decision_record_id ?? accountDecision.decision_id,
                  decision: action,
                  decision_authority: "account_adaptive_mechanics",
                  live_decision_authority: true,
                  state_paced_authoritative: false,
                  edge_lifecycle: accountDecision.edge_lifecycle ?? null,
                  edge_execution_eligible: accountDecision.edge_execution_eligible === true,
                  hierarchy: accountDecision.hierarchy ?? null,
                }
              : null,
          );
        }
      } catch (reason) {
        if (active) {
          setQuoteReady(false);
          setLiveDecision(null);
          setQuoteStatus(reason instanceof Error
            ? reason.message
            : "Live quote or selected account Mechanics decision is unavailable.");
        }
      } finally {
        inFlight = false;
        if (active) setDecisionLoading(false);
      }
    };
    void refreshLiveState();
    const interval = window.setInterval(() => { void refreshLiveState(); }, 5_000);
    return () => {
      active = false;
      window.clearInterval(interval);
    };
  }, [open, selectedAccount?.broker_id, selectedAccount?.account_id, symbol, orderInstrumentId]);

  useEffect(() => {
    if (!open || !selectedAccount) {
      setReadiness(null);
      return;
    }
    let active = true;
    setReadiness(null);
    const refreshReadiness = () => {
      getQoinBrokerReadiness([selectedAccount.broker_id], selectedAccount.account_id, orderInstrumentId)
        .then((result) => { if (active) setReadiness(result); })
        .catch((reason) => {
          if (active) setError(reason instanceof Error ? reason.message : "Live account readiness could not be checked.");
        });
    };
    refreshReadiness();
    const interval = window.setInterval(refreshReadiness, 30_000);
    return () => { active = false; window.clearInterval(interval); };
  }, [open, selectedAccount?.broker_id, selectedAccount?.account_id, orderInstrumentId]);

  useEffect(() => {
    if (!open || !fxPair) { setRoutePreview(null); setRouteLoading(false); return; }
    let active = true;
    setRoutePreview(null); setRouteLoading(true);
    getQoinForexRoutePreview(fxPair).then((result) => {
      if (!active) return;
      setRoutePreview(result);
      if (result.best_route) setAccountKey(current => current || (result.best_route!.broker_id + ":" + result.best_route!.account_id));
    }).catch((reason) => {
      if (active) setError(reason instanceof Error ? reason.message : "FX route discovery failed.");
    }).finally(() => { if (active) setRouteLoading(false); });
    return () => { active = false; };
  }, [open, fxPair]);

  useEffect(() => {
    if (!open) return;
    let active = true;
    setHistoryLoading(true);
    setHistoryError("");
    getQoinOrderHistory().then((result) => {
      if (active) setOrderHistory(result.items);
    }).catch((reason) => {
      if (active) setHistoryError(reason instanceof Error ? reason.message : "Live order history is unavailable.");
    }).finally(() => {
      if (active) setHistoryLoading(false);
    });
    return () => { active = false; };
  }, [open]);

  async function refreshOrderHistory() {
    try {
      const result = await getQoinOrderHistory();
      setOrderHistory(result.items);
      setHistoryError("");
    } catch (reason) {
      setHistoryError(reason instanceof Error ? reason.message : "Live order history is unavailable.");
    }
  }

  async function reconcileHistoryOrder(clientOrderId: string) {
    setHistoryBusyId(clientOrderId);
    try {
      await reconcileQoinOrder(clientOrderId);
      await refreshOrderHistory();
    } catch (reason) {
      setHistoryError(reason instanceof Error ? reason.message : "Order reconciliation failed.");
    } finally {
      setHistoryBusyId("");
    }
  }

  async function cancelHistoryOrder(item: QoinOrderHistoryItem) {
    const brokerOrderId = item.broker_receipt?.broker_order_id;
    if (!brokerOrderId || orderOperationBusyId || !window.confirm("Cancel this pending broker order?")) return;
    const key = clientOrderId();
    setOrderOperationBusyId(item.client_order_id);
    setHistoryError("");
    try {
      await cancelQoinBrokerOrder(
        brokerOrderId,
        { broker_id: item.broker_id, account_id: item.account_id },
        key,
      );
      const status = await getQoinOrderOperation(key);
      setHistoryError("Cancellation operation: " + (status.reconciliation_status ?? status.status)
        + (status.reconciliation_required ? " · broker reconciliation still required" : ""));
      await refreshOrderHistory();
    } catch (reason) {
      setHistoryError((reason instanceof Error ? reason.message : "Broker cancellation is unresolved.")
        + " Reconcile the original operation before retrying.");
    } finally {
      setOrderOperationBusyId("");
    }
  }

  async function amendHistoryOrder(item: QoinOrderHistoryItem) {
    const brokerOrderId = item.broker_receipt?.broker_order_id;
    if (!brokerOrderId || orderOperationBusyId) return;
    const draft = orderAmendDrafts[item.client_order_id] ?? { price: "", stop_loss: "", take_profit: "" };
    if (!draft.price.trim() && !draft.stop_loss.trim() && !draft.take_profit.trim()) {
      setHistoryError("Enter a new pending entry price, stop-loss or take-profit.");
      return;
    }
    const key = clientOrderId();
    setOrderOperationBusyId(item.client_order_id);
    setHistoryError("");
    try {
      await modifyQoinBrokerOrder(
        brokerOrderId,
        {
          broker_id: item.broker_id,
          account_id: item.account_id,
          ...(draft.price.trim() ? { price: draft.price.trim() } : {}),
          ...(draft.stop_loss.trim() ? { stop_loss: draft.stop_loss.trim() } : {}),
          ...(draft.take_profit.trim() ? { take_profit: draft.take_profit.trim() } : {}),
        },
        key,
      );
      const status = await getQoinOrderOperation(key);
      setHistoryError("Amendment operation: " + (status.reconciliation_status ?? status.status)
        + (status.reconciliation_required ? " · broker reconciliation still required" : ""));
      await refreshOrderHistory();
    } catch (reason) {
      setHistoryError((reason instanceof Error ? reason.message : "Broker order amendment is unresolved.")
        + " Reconcile the original operation before retrying.");
    } finally {
      setOrderOperationBusyId("");
    }
  }

  async function refreshBrokerPositions() {
    if (!selectedAccount) return;
    setPositionsLoading(true);
    try {
      const result = await getQoinBrokerPositions(selectedAccount.broker_id, selectedAccount.account_id);
      setLivePositions(result.items);
      setPositionError("");
    } catch (reason) {
      setPositionError(reason instanceof Error ? reason.message : "Broker position inventory is unavailable.");
    } finally {
      setPositionsLoading(false);
    }
  }

  async function closeBrokerPosition(position: QoinBrokerPosition, partial: boolean) {
    if (!selectedAccount || positionBusyId) return;
    const volume = partial ? (partialCloseVolumes[position.position_id] ?? "").trim() : "";
    if (!window.confirm(partial
      ? "Send a real-money partial close for " + position.instrument_id + "?"
      : "Close the entire real-money position in " + position.instrument_id + "?")) return;
    if (partial && (!volume || !Number.isFinite(Number(volume)) || Number(volume) <= 0 || Number(volume) >= Number(position.quantity))) {
      setPositionError("Partial-close volume must be positive and smaller than the current broker position quantity.");
      return;
    }
    const key = clientOrderId();
    setPositionBusyId(position.position_id);
    setPositionError("");
    try {
      await closeQoinBrokerPosition(
        position.position_id,
        { broker_id: selectedAccount.broker_id, account_id: selectedAccount.account_id, ...(partial ? { volume } : {}) },
        key,
      );
      const status: QoinBrokerOperationStatus = await getQoinPositionOperation(key);
      setPositionOperationStates(current => ({ ...current, [position.position_id]: status.reconciliation_status ?? status.status }));
      await refreshBrokerPositions();
    } catch (reason) {
      setPositionError((reason instanceof Error ? reason.message : "Broker position close is unresolved.")
        + " Check the original operation before attempting another close.");
      setPositionOperationStates(current => ({ ...current, [position.position_id]: "reconciliation_required" }));
    } finally {
      setPositionBusyId("");
    }
  }

  async function amendPositionProtection(position: QoinBrokerPosition) {
    if (!selectedAccount || positionBusyId) return;
    const stopLoss = (positionStopLossDrafts[position.position_id] ?? position.stop_loss ?? "").trim();
    const takeProfit = (positionTakeProfitDrafts[position.position_id] ?? position.take_profit ?? "").trim();
    if (!stopLoss && !takeProfit) {
      setPositionError("Supply at least one positive stop-loss or take-profit price.");
      return;
    }
    const key = clientOrderId();
    setPositionBusyId(position.position_id);
    setPositionError("");
    try {
      await modifyQoinBrokerPositionProtection(
        position.position_id,
        {
          broker_id: selectedAccount.broker_id,
          account_id: selectedAccount.account_id,
          ...(stopLoss ? { stop_loss: stopLoss } : {}),
          ...(takeProfit ? { take_profit: takeProfit } : {}),
        },
        key,
      );
      const status: QoinBrokerOperationStatus = await getQoinPositionOperation(key);
      setPositionOperationStates(current => ({ ...current, [position.position_id]: status.reconciliation_status ?? status.status }));
      await refreshBrokerPositions();
    } catch (reason) {
      setPositionError((reason instanceof Error ? reason.message : "Broker protection amendment is unresolved.")
        + " Reconcile the original operation before retrying.");
      setPositionOperationStates(current => ({ ...current, [position.position_id]: "reconciliation_required" }));
    } finally {
      setPositionBusyId("");
    }
  }

  useEffect(() => {
    if (!open || !selectedAccount || selectedCapabilities?.position_inventory !== true) {
      setLivePositions([]);
      setPositionsLoading(false);
      setPositionError("");
      return;
    }
    setLivePositions([]);
    setPositionError("");
    let active = true;
    let inFlight = false;
    const refresh = async () => {
      if (inFlight) return;
      inFlight = true;
      setPositionsLoading(true);
      try {
        const result = await getQoinBrokerPositions(selectedAccount.broker_id, selectedAccount.account_id);
        if (active) {
          setLivePositions(result.items);
          setPositionError("");
        }
      } catch (reason) {
        if (active) setPositionError(reason instanceof Error ? reason.message : "Broker position inventory is unavailable.");
      } finally {
        inFlight = false;
        if (active) setPositionsLoading(false);
      }
    };
    void refresh();
    const interval = window.setInterval(() => { void refresh(); }, 5_000);
    return () => { active = false; window.clearInterval(interval); };
  }, [open, selectedAccount?.broker_id, selectedAccount?.account_id, selectedCapabilities?.position_inventory]);

  const quantityValue = Number(quantity);
  const stopValue = Number(protectiveStop);
  const canReview = Boolean(
    selectedAccount
    && selectedAccount.account_type === "live"
    && selectedAccount.status === "active"
    && selectedAccount.trading_enabled
    && readiness?.can_submit
    && readiness.dispatch_enabled
    && selectedCapabilities?.market_orders === true
    && selectedCapabilities?.native_protective_orders === true
    && readiness.items.some((item) => item.id === selectedAccount.broker_id && item.execution_ready)
    && quoteReady
    && !decisionLoading
    && !!liveDecision?.decision_id
    && liveDecision.state_paced_authoritative === false
    && liveDecision.decision_authority === "account_adaptive_mechanics"
    && liveDecision.live_decision_authority === true
    && liveDecision.edge_execution_eligible === true
    && (liveDecision.decision === "BUY" || liveDecision.decision === "SELL")
    && (!fxPair || (!routeLoading && !!routePreview?.routes.some(route => route.broker_id === selectedAccount.broker_id && route.account_id === selectedAccount.account_id)))
    && (!lastClientOrderId || (
      ["confirmed", "rejected", "failed", "filled", "cancelled", "canceled", "expired"].includes(reconciledReceipt?.status ?? "")
      && reconciledReceipt?.reconciliation_required !== true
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
        decision_id: liveDecision!.decision_id!,
        broker_id: selectedAccount.broker_id,
        order: {
          client_order_id: orderId,
          account_id: selectedAccount.account_id,
          instrument_id: orderInstrumentId,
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
      const message = reason instanceof Error ? reason.message : "The broker request did not return a confirmed acknowledgement.";
      let safeToStartAnotherOrder = false;
      try {
        const history = await getQoinOrderHistory();
        setOrderHistory(history.items);
        const existing = history.items.find(item => item.client_order_id === orderId);
        safeToStartAnotherOrder = !!existing
          && existing.reconciliation_required !== true
          && (
            existing.dispatch_started !== true
            || ["rejected", "failed", "rejected_preflight"].includes(existing.status)
          );
      } catch {
        // If the durable ledger cannot be checked, keep the original order locked for reconciliation.
      }
      if (safeToStartAnotherOrder) {
        setLastClientOrderId("");
        setError(message);
      } else {
        setError(message + " Reconcile this original client order ID before attempting another trade.");
      }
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
      else setError("The broker operation is still pending. Reconcile again before submitting another order.");
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "The broker order could not be reconciled.");
    } finally {
      setReconcileBusy(false);
    }
  }

  async function updateKillSwitch(scope: "owner" | "global") {
    setKillSwitchBusy(true); setStatusError("");
    try {
      if (scope === "owner") {
        const next = ownerKillSwitch?.engaged ? await releaseQoinKillSwitch() : await engageQoinKillSwitch();
        setOwnerKillSwitch(next);
      } else {
        const next = globalKillSwitch?.engaged ? await releaseQoinGlobalKillSwitch() : await engageQoinGlobalKillSwitch();
        setGlobalKillSwitch(next);
      }
      const [scanner, ownerState, globalState] = await Promise.all([
        getQoinScannerState(), getQoinKillSwitch(), getQoinGlobalKillSwitch(),
      ]);
      setScannerState(scanner); setOwnerKillSwitch(ownerState); setGlobalKillSwitch(globalState);
    } catch (reason) {
      setStatusError(reason instanceof Error ? reason.message : "Kill-switch state could not be updated.");
    } finally {
      setKillSwitchBusy(false);
    }
  }

  return <section className="qoin-live-trading" aria-label="Live broker trading">
    <div className="qoin-live-trading-heading">
      <div><p className="eyebrow">REAL-MONEY EXECUTION</p><h3>Live trading · {name}</h3><p>Your wallet and broker balance are separate. Live orders stay locked until a wallet-to-broker transfer is confirmed and reconciled in this account.</p></div>
      <button type="button" onClick={() => { setOpen(value => !value); setReview(false); setError(""); }} aria-expanded={open}>{open ? "Close" : "Go live"}</button>
    </div>
    {open ? <div className="qoin-live-trading-body">
      <div className="qoin-live-status-strip" aria-live="polite">
        <div><strong>Scanner</strong><span>{scannerState?.desired_state ?? "loading"} · {scannerState?.status ?? "unknown"}</span></div>
        <div><strong>Lease</strong><span>{scannerState?.lease_expired ? "expired" : scannerState?.lease_owner ? "held" : "not held"} · {scannerState?.heartbeat_at_ms ? new Date(scannerState.heartbeat_at_ms).toLocaleTimeString() : "no heartbeat"}</span></div>
        <div><strong>Last cycle</strong><span>{scannerState?.last_cycle_at_ms ? new Date(scannerState.last_cycle_at_ms).toLocaleTimeString() : "—"}</span></div>
        <div><strong>Last decision</strong><span>{scannerState?.last_decision_id ?? "—"}</span></div>
        <div><strong>Last order</strong><span>{scannerState?.last_order_result ?? "—"}</span></div>
        {scannerState?.last_opportunity_skip_reason ? <div><strong>Skip reason</strong><span>{scannerState.last_opportunity_skip_reason}</span></div> : null}
      </div>
      <div className="qoin-live-status-strip" aria-label="Live recovery status">
        <div><strong>Recovery</strong><span>{liveSessionStatus?.recovery_ready === true ? "ready" : "blocked or unknown"}</span></div>
        <div><strong>Queue intents</strong><span>{liveSessionStatus?.live_queue?.length ?? "—"}</span></div>
        <div><strong>Unresolved</strong><span>{liveSessionStatus?.live_queue?.filter(item => ["reconciliation_required", "processing", "unknown"].includes((item.status ?? "").toLowerCase())).length ?? "—"}</span></div>
        <div><strong>Worker heartbeat</strong><span>{liveSessionStatus?.live_worker_heartbeats?.some(item => (item.lease_expires_at_ms ?? 0) > Date.now()) ? "active" : "missing / expired"}</span></div>
        <div><strong>Active alerts</strong><span>{liveSessionStatus?.live_alerts?.length ?? "—"}</span></div>
      </div>
      {(liveSessionStatus?.live_alerts?.length ?? 0) > 0 ? <div className="qoin-live-error" role="alert">
        {liveSessionStatus!.live_alerts!.slice(0, 5).map((alert, index) => <p key={alert._id ?? index}>{alert.severity ?? "alert"} · {alert.message ?? alert.alert_type ?? "Live execution requires attention"}</p>)}
      </div> : null}
      {(liveSessionStatus?.live_queue?.some(item => ["reconciliation_required", "processing", "unknown"].includes((item.status ?? "").toLowerCase()))) ? <p className="qoin-live-error" role="alert">One or more Live intents are unresolved. New execution readiness must remain blocked until server reconciliation completes.</p> : null}
      <div className="qoin-live-kill-switches">
        <div><strong>Owner kill switch</strong><span>{ownerKillSwitch?.engaged ? "ENGAGED" : "released"}</span>
          <button type="button" disabled={killSwitchBusy || !ownerKillSwitch} onClick={() => void updateKillSwitch("owner")}>
            {ownerKillSwitch?.engaged ? "Release owner switch" : "Engage owner switch"}
          </button>
        </div>
        <div><strong>Global kill switch</strong><span>{globalKillSwitch?.engaged ? "ENGAGED" : "released"}</span>
          <button type="button" disabled={killSwitchBusy || !globalKillSwitch} onClick={() => void updateKillSwitch("global")}>
            {globalKillSwitch?.engaged ? "Release global switch" : "Engage global switch"}
          </button>
        </div>
      </div>
      {accounts.length > 0 ? <div className="qoin-live-connected-accounts">
        <strong>Connected live accounts</strong>
        {accounts.map(account => {
          const provider = providerCatalogue?.items.find(item => item.id === account.broker_id);
          const latest = orderHistory.filter(order => order.account_id === account.account_id && order.broker_id === account.broker_id)
            .sort((a, b) => String(b.updated_at ?? "").localeCompare(String(a.updated_at ?? "")))[0];
          return <div key={account.broker_id + ":" + account.account_id}>
            <span>{provider?.name ?? account.broker_id} · {account.account_name}</span>
            <small>{account.environment ?? account.account_type} · {account.base_currency} · {account.trading_enabled ? "trading enabled" : "trading disabled"}</small>
            <small>Last order: {latest?.status ?? "none"}{latest?.reconciliation_required ? " · reconciliation required" : ""}</small>
          </div>;
        })}
      </div> : null}
      {statusError ? <p className="qoin-live-error" role="alert">{statusError}</p> : null}
      {loadingAccounts ? <p>Loading your mapped broker accounts…</p> : <><BrokerOAuthConnect onConnected={async () => {
         const result = await getQoinBrokerAccounts();
         const liveAccounts = result.items.filter(item => item.account_type === "live" && item.status === "active" && item.account_verified === true);
         setAccounts(liveAccounts);
         if (liveAccounts[0]) setAccountKey(liveAccounts[0].broker_id + ":" + liveAccounts[0].account_id);
       }} /><BrokerCredentialConnect onConnected={async () => {
        const result = await getQoinBrokerAccounts();
        const liveAccounts = result.items.filter(item => item.account_type === "live" && item.status === "active");
        setAccounts(liveAccounts);
        if (liveAccounts[0]) setAccountKey(liveAccounts[0].broker_id + ":" + liveAccounts[0].account_id);
      }} />
      {accounts.length === 0 ? <p>No eligible live account is connected yet. Connect a supported broker platform account above. Real-money orders require an account-specific, provider-confirmed wallet-to-broker funding transfer and all execution checks.</p> : <>
        <label>Live broker account
          <select value={accountKey} onChange={(event) => { setAccountKey(event.target.value); setReview(false); setReceipt(null); }}>
            <option value="" disabled>Select a verified live account</option>
            {accounts.map((account) => <option key={account.broker_id + ":" + account.account_id} value={account.broker_id + ":" + account.account_id}>
              {account.account_name} · {account.base_currency} · {account.account_type.toUpperCase()}
            </option>)}
          </select>
        </label>
        {selectedAccount ? <p className="qoin-live-account-state">{selectedAccount.status} · {selectedAccount.trading_enabled ? "account trading permission enabled" : "account trading permission locked"}</p> : null}
        <div className="qoin-live-account-state">
          <strong>Authoritative state-paced vector signal</strong>
          {decisionLoading ? <p>Loading the latest seven-force decision…</p>
            : liveDecision?.decision === "BUY" || liveDecision?.decision === "SELL"
              ? <p>{liveDecision.decision} · score {typeof liveDecision.score === "number" ? liveDecision.score.toFixed(4) : "—"} · {liveDecision.model_version ?? "state-paced vector engine"}</p>
              : <p>{liveDecision?.decision ?? "WAIT"} · No executable BUY/SELL signal. Live order review remains disabled.</p>}
          <small>Broker account daily loss, margin, order size and protective-stop risk are rechecked by the server before dispatch.</small>
          {liveDecision?.decision_id ? <small>Decision {liveDecision.decision_id}</small> : null}
        </div>
        <div className="qoin-live-order-fields">
          <label>Signal direction<input value={liveDecision?.decision === "BUY" || liveDecision?.decision === "SELL" ? liveDecision.decision : "WAIT"} readOnly /></label>
          <label>Volume (lots)<input inputMode="decimal" value={quantity} onChange={(event) => { setQuantity(event.target.value); setReview(false); }} /></label>
          <label>Protective stop price<input inputMode="decimal" value={protectiveStop} onChange={(event) => { setProtectiveStop(event.target.value); setReview(false); }} placeholder="Required for a new position" /></label>
        </div>
        {fxPair ? <div className="qoin-live-account-state">
          <strong>Forex quote routing · {fxPair}</strong>
          {routeLoading ? <p>Comparing fresh quotes across your connected FX accounts…</p>
            : routePreview?.best_route ? <p>Best quoted route: {routePreview.best_route.broker_id.toUpperCase()} · {routePreview.best_route.spread_bps} bps · {routePreview.best_route.quote_age_ms} ms old</p>
            : <p>No connected account currently has a fresh quote. Live FX submission is disabled.</p>}
          {routePreview?.routes.map(route => <p key={route.broker_id+":"+route.account_id}>{route.broker_id.toUpperCase()} · {route.bid}/{route.ask} · {route.spread_bps} bps</p>)}
        </div> : null}
        {readiness ? <div className={readiness.can_submit && quoteReady ? "qoin-live-readiness ready" : "qoin-live-readiness blocked"}>
          <strong>{readiness.can_submit && quoteReady ? "Live account ready" : "Live execution blocked"}</strong>
          {readiness.blockers.map((item) => <small key={item}>{item}</small>)}
          <small>{selectedSnapshot ? "Verified broker account · Balance " + (selectedSnapshot.balance ?? "not reported") + " " + selectedSnapshot.account_currency + " · Equity " + selectedSnapshot.equity + " · Available margin " + selectedSnapshot.available_margin + " · Gross exposure " + selectedSnapshot.gross_exposure + " · Open positions " + selectedSnapshot.open_positions + " · Pending orders " + selectedSnapshot.pending_orders : "Verified broker account balance/equity snapshot is unavailable."}</small>
          <small>{quoteStatus}</small>
        </div> : <p>Checking selected broker account and operator release gates…</p>}
        {!quoteReady ? <p className="qoin-live-account-state">{quoteStatus || "Waiting for a fresh broker quote…"}</p> : null}
        {review ? <div className="qoin-live-order-review">
          <strong>Review before sending</strong>
          <span>{side.toUpperCase()} {quantity} {symbol}</span>
          <span>{selectedAccount?.account_name} · Market order</span>
          <span>Attached protective stop: {protectiveStop}</span>
          <p>This submits a real-money market position to the selected broker. Qoin will run server-side quote, margin, instrument and portfolio-risk checks first.</p>
          <button type="button" disabled={!canReview || busy} onClick={() => void commitOrder()}>{busy ? "Submitting…" : "Confirm & submit live order"}</button>
        </div> : <button className="qoin-live-review-button" type="button" disabled={!canReview} onClick={() => setReview(true)}>Review live order</button>}
      </>}</>}
      {error ? <p className="qoin-live-error" role="alert">{error}</p> : null}
      {error && lastClientOrderId ? <button type="button" className="qoin-live-review-button" disabled={selectedCapabilities?.order_reconciliation !== true || reconcileBusy} onClick={() => void reconcileOrder()}>{reconcileBusy ? "Checking broker…" : "Reconcile original order"}</button> : null}
      {receipt ? <div className="qoin-live-receipt" role="status"><strong>Broker operation acknowledged</strong><span>{receipt.broker_receipt.status} · Operation {receipt.broker_receipt.broker_order_id}</span><small>Risk-checked notional: {receipt.risk.notional_account_currency} · Maximum loss at stop: {receipt.risk.maximum_loss_account_currency}</small><button type="button" className="qoin-live-review-button" disabled={reconcileBusy} onClick={() => void reconcileOrder()}>{reconcileBusy ? "Checking broker…" : "Check execution status"}</button></div> : null}
      {reconciledReceipt ? <div className="qoin-live-receipt" role="status"><strong>Broker operation reconciled</strong><span>{reconciledReceipt.status} · {reconciledReceipt.broker_order_id}</span></div> : null}
      <div className="qoin-live-order-history">
        <div className="qoin-live-order-history-heading">
          <strong>Broker-confirmed open positions</strong>
          <button type="button" className="qoin-live-review-button" onClick={() => void refreshBrokerPositions()} disabled={selectedCapabilities?.position_inventory !== true || positionsLoading}>Refresh</button>
        </div>
        {positionsLoading ? <p>Refreshing broker positions…</p> : null}
        {positionError ? <p className="qoin-live-error" role="alert">{positionError}</p> : null}
        {selectedCapabilities?.position_inventory !== true ? <p>This provider does not expose verified position inventory for the selected account and instrument.</p> : !positionsLoading && livePositions.length === 0 ? <p>No open positions reported by this broker account.</p> : null}
        {livePositions.map((position) => <div className="qoin-live-receipt" key={position.position_id}>
          <strong>{position.instrument_id} · {position.side.toUpperCase()}</strong>
          <span>Qty {position.quantity} · Entry {position.entry_price} · Mark {position.mark_price}</span>
          <small>Unrealized P/L {position.unrealized_pnl} · SL {position.stop_loss ?? "—"} · TP {position.take_profit ?? "—"}</small>
          <div className="qoin-live-order-fields">
            <label>Partial close volume<input inputMode="decimal" value={partialCloseVolumes[position.position_id] ?? ""} onChange={(event) => setPartialCloseVolumes(current => ({ ...current, [position.position_id]: event.target.value }))} placeholder="Optional broker quantity" /></label>
            <label>Stop-loss<input inputMode="decimal" value={positionStopLossDrafts[position.position_id] ?? position.stop_loss ?? ""} onChange={(event) => setPositionStopLossDrafts(current => ({ ...current, [position.position_id]: event.target.value }))} placeholder="Existing level preserved if blank" /></label>
            <label>Take-profit<input inputMode="decimal" value={positionTakeProfitDrafts[position.position_id] ?? position.take_profit ?? ""} onChange={(event) => setPositionTakeProfitDrafts(current => ({ ...current, [position.position_id]: event.target.value }))} placeholder="Existing level preserved if blank" /></label>
          </div>
          <div className="qoin-live-order-actions">
            <button type="button" className="qoin-live-review-button" disabled={selectedCapabilities?.close_positions !== true || positionBusyId === position.position_id || !!positionBusyId} onClick={() => void closeBrokerPosition(position, false)}>{positionBusyId === position.position_id ? "Processing…" : "Close position"}</button>
            <button type="button" className="qoin-live-review-button" disabled={selectedCapabilities?.partial_close_positions !== true || positionBusyId === position.position_id || !!positionBusyId} onClick={() => void closeBrokerPosition(position, true)}>Partial close</button>
            <button type="button" className="qoin-live-review-button" disabled={selectedCapabilities?.position_protection !== true || positionBusyId === position.position_id || !!positionBusyId} onClick={() => void amendPositionProtection(position)}>Update protection</button>
          </div>
          {positionOperationStates[position.position_id] ? <small>Last operation: {positionOperationStates[position.position_id]}</small> : null}
        </div>)}
      </div>
      <div className="qoin-live-order-history">
        <div className="qoin-live-order-history-heading">
          <strong>Recent broker orders</strong>
          <button type="button" className="qoin-live-review-button" onClick={() => void refreshOrderHistory()} disabled={historyLoading}>Refresh</button>
        </div>
        {historyLoading ? <p>Loading order history…</p> : null}
        {historyError ? <p role="alert">{historyError}</p> : null}
        {!historyLoading && orderHistory.length === 0 ? <p>No broker orders recorded yet.</p> : null}
        {orderHistory.slice(0, 8).map((item) => {
          const order = item.request?.order;
          const lifecycle = item.execution_lifecycle;
          const brokerOrderId = item.broker_receipt?.broker_order_id;
          const pendingOrder = Boolean(order && (order.order_type === "limit" || order.order_type === "stop") && brokerOrderId
            && !["filled", "rejected", "failed", "cancelled", "canceled", "expired"].includes(item.status.toLowerCase())
            && !["filled", "rejected", "failed", "cancelled", "canceled", "expired"].includes((item.broker_status ?? "").toLowerCase()));
          const draft = orderAmendDrafts[item.client_order_id] ?? {
            price: order?.limit_price ?? order?.stop_price ?? "",
            stop_loss: "",
            take_profit: "",
          };
          const needsReconciliation = item.reconciliation_required === true
            || (item.dispatch_started === true
              && !["filled", "rejected", "failed", "rejected_preflight", "cancelled", "canceled", "expired"].includes(item.status));
          return <div className="qoin-live-receipt" key={item.client_order_id}>
            <strong>{item.broker_id.toUpperCase()} · {order?.instrument_id ?? item.account_id}</strong>
            <span>{item.status} · {order?.side?.toUpperCase() ?? "ORDER"} {order?.quantity ?? ""}</span>
            {lifecycle ? <small>
              Filled {lifecycle.filled_quantity}/{lifecycle.requested_quantity}
              {lifecycle.average_fill_price ? " · average " + lifecycle.average_fill_price : ""}
              {lifecycle.total_fees && lifecycle.fee_currency ? " · fees " + lifecycle.total_fees + " " + lifecycle.fee_currency : ""}
            </small> : null}
            {item.reconciliation_required ? <small>Broker reconciliation still required; do not resubmit this order.</small> : null}
            {needsReconciliation ? <button type="button" className="qoin-live-review-button"
              disabled={selectedCapabilities?.order_reconciliation !== true || historyBusyId === item.client_order_id}
              onClick={() => void reconcileHistoryOrder(item.client_order_id)}>
              {historyBusyId === item.client_order_id ? "Reconciling…" : "Reconcile"}
            </button> : null}
            {pendingOrder ? <>
              <div className="qoin-live-order-fields">
                <label>New entry price<input inputMode="decimal" value={draft.price} onChange={(event) => setOrderAmendDrafts(current => ({ ...current, [item.client_order_id]: { ...draft, price: event.target.value } }))} placeholder="Keep current price" /></label>
                <label>New stop-loss<input inputMode="decimal" value={draft.stop_loss} onChange={(event) => setOrderAmendDrafts(current => ({ ...current, [item.client_order_id]: { ...draft, stop_loss: event.target.value } }))} placeholder="Keep current level" /></label>
                <label>New take-profit<input inputMode="decimal" value={draft.take_profit} onChange={(event) => setOrderAmendDrafts(current => ({ ...current, [item.client_order_id]: { ...draft, take_profit: event.target.value } }))} placeholder="Keep current level" /></label>
              </div>
              <div className="qoin-live-order-actions">
                <button type="button" className="qoin-live-review-button" disabled={selectedCapabilities?.amend_orders !== true || !!orderOperationBusyId} onClick={() => void amendHistoryOrder(item)}>{orderOperationBusyId === item.client_order_id ? "Amending…" : "Amend pending order"}</button>
                <button type="button" className="qoin-live-review-button" disabled={selectedCapabilities?.cancel_orders !== true || !!orderOperationBusyId} onClick={() => void cancelHistoryOrder(item)}>{orderOperationBusyId === item.client_order_id ? "Processing…" : "Cancel pending order"}</button>
              </div>
            </> : null}
          </div>;
        })}
      </div>
      <small>{selectedCapabilities ? "Provider capabilities for " + orderInstrumentId + ": market " + (selectedCapabilities.market_orders ? "yes" : "no") + " · amend " + (selectedCapabilities.amend_orders ? "yes" : "no") + " · cancel " + (selectedCapabilities.cancel_orders ? "yes" : "no") + " · inventory " + (selectedCapabilities.position_inventory ? "yes" : "no") + " · full/partial close " + (selectedCapabilities.close_positions && selectedCapabilities.partial_close_positions ? "yes" : "no") + " · protection " + (selectedCapabilities.position_protection ? "yes" : "no") + " · execution history " + (selectedCapabilities.execution_history ? "yes" : "no") + " · commission schedule " + (selectedCapabilities.commission_schedule ? "yes" : "no") + " · order/position reconciliation " + (selectedCapabilities.order_reconciliation && selectedCapabilities.position_reconciliation ? "yes" : "no") + " · financing costs " + (selectedCapabilities.financing_costs ? "yes" : "no") + " · account snapshot " + (selectedCapabilities.account_snapshots ? "yes" : "no") + " · instrument specs " + (selectedCapabilities.instrument_specifications ? "yes" : "no") + " · internal account transfers " + (selectedCapabilities.internal_account_transfers ? "yes" : "no") + " · wallet funding " + (selectedCapabilities.wallet_to_broker_funding ? "yes" : "no") + " · broker-to-wallet " + (selectedCapabilities.broker_to_wallet_withdrawals ? "yes" : "no") : "Provider capabilities for this account and instrument are unavailable; live actions remain disabled until verified."}</small>
    </div> : null}
  </section>;
}
