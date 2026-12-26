import React, { useEffect, useMemo, useRef, useState } from "react";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { Alert, Image } from "react-native";
import { Modal, Pressable, ScrollView, StyleSheet, Text as NativeText, type TextProps, TextInput as NativeTextInput, type TextInputProps, View } from "react-native";
import Svg, { Circle, Line, Polygon, Polyline, Rect, Text as SvgText } from "react-native-svg";
import MobileMechanicsScreen from "../components/MobileMechanicsScreen";
import { MarketCoveragePanel } from "../components/MarketCoveragePanel";
import { SafeAreaView, useSafeAreaInsets } from "react-native-safe-area-context";
import { subscribeQoinAuth, signOutQoinUser, getQoinBrokerSelections, saveQoinBrokerSelections, getQoinBrokerReadiness, getQoinNotifications, getQoinNotificationPreferences, updateQoinNotificationPreferences, recordQoinNotification, markQoinNotificationsRead, getQoinAlgorithmDecision, getInstrumentVector, getQoinAlgorithmSelections, saveQoinAlgorithmSelection, getQoinMarketState, getQoinCalendar, getQoinInstruments, getQoinStocksInstruments, getQoinNews, getQoinAlgorithmCatalogue, getQoinBrokerCatalogue, getQoinHistoricalBacktestProviders, getQoinBrokerAccountPurposeSelections, getQoinBacktestSessions, getQoinBacktestSession, startQoinBacktestSession, cancelQoinBacktestSession, startQoinAutonomousBacktest, getQoinAutonomousBacktest, listQoinAutonomousBacktests, cancelQoinAutonomousBacktest, getQoinBacktestRunSummary, getQoinBacktestDecision, getQoinBacktestEquity, getQoinBacktestTrades, getQoinBacktestDecisions, startQoinBacktestWalkForward, getQoinBacktestWalkForwardStatus, runQoinBacktestFeeSweep, getQoinBacktestFeeSweepStatus, getQoinOperatingCycle, configureQoinOperatingCycle, startQoinOperatingCycle, stopQoinOperatingCycle, getQoinPaperSession, getQoinScannerState, getQoinValidatedOpportunities, getQoinMarketDataCoverage, getQoinMarketProviderHealth, type QoinMarketDataCoverage, type QoinMarketProviderHealth, type QoinScannerSnapshot, startQoinScanner, stopQoinScanner, type QoinValidatedOpportunity, type QoinOperatingCycleConfig, type QoinOperatingCycleSnapshot, type QoinPaperSessionSnapshot, subscribeQoinStream, QOIN_FEATURE_NAMES, type QoinAlgorithmCatalogue, type QoinBacktestSession, type QoinAutonomousBacktestChild, type QoinHistoricalBacktestProvider, type QoinWalkForwardStatus, type QoinFeeSweepStatus, type QoinVectorDecision, type QoinMarketState, type QoinNewsItem, type QoinInstrument, type QoinStreamUpdate, type QoinMacroEvent, type QoinNotificationPreferences, type QoinUser } from "@qoin/core";

type Market = QoinInstrument["asset_class"];

const QOIN_DEFAULT_AVATAR_URL = "https://images.unsplash.com/photo-1500648767791-00dcc994a43e?w=160&h=160&fit=crop&crop=faces&auto=format";
type Instrument = {
  symbol: string;
  engineSymbol: string;
  name: string;
  market: Market;
  detail: string;
  venue: string;
  engineVenue: string;
  provider: string;
  providerStatus?: string;
  quoteCurrency?: string;
  archived: boolean;
  tint: string;
  demo?: boolean;
  demoPrice?: number;
  validatedDecision?: "BUY" | "SELL";
  validatedNetEdgeBps?: number;
  signalSnapshotId?: string;
  savedDecision?: QoinVectorDecision;
  validationEvidenceId?: string;
  validationEvidenceObservedAtMs?: number;
  validationEvidenceExpiresAtMs?: number;
  portfolioRiskSnapshotId?: string;
};

type Props = { mode: "Archive" | "Forex" | "Stocks" | "Derivatives"; onAuthRequested: () => void; onWalletRequested?: () => void; onSettingsRequested?: () => void; onPositionsRequested?: () => void; onHeaderVisibilityChange?: (visible: boolean) => void; onNavigateTab?: (tab: "Archive" | "Forex" | "Stocks" | "Derivatives") => void };

function Text(props: TextProps) {
  const flattened = StyleSheet.flatten(props.style);
  const weight = flattened?.fontWeight;
  const fontFamily = flattened?.fontFamily ?? (weight === "700" || weight === "800" || weight === "900" || weight === "bold" ? "DMSans_700Bold" : weight === "500" || weight === "600" ? "DMSans_500Medium" : "DMSans_400Regular");
  return <NativeText {...props} style={[{ fontFamily }, props.style]} />;
}

function TextInput(props: TextInputProps) {
  return <NativeTextInput {...props} selectionColor={props.selectionColor ?? "#F0B90B"} style={[{ fontFamily: "DMSans_400Regular" }, props.style]} />;
}
type QoinNotification = { id: string; symbol: string; title: string; body: string; kind: "signal" | "liquidation"; createdAt: number; read: boolean; details: string };
const QOIN_FEATURE_SHORT_NAMES = ["OFI", "LQTY", "VOL", "FUND", "OIΔ", "LIQ", "BASIS"] as const;
const QOIN_FEATURE_EXPLANATIONS: Record<string, string> = {
  order_flow_imbalance: "Whether recent trades show more aggressive buying or selling.",
  liquidity_imbalance: "Whether more visible orders are waiting on the buy side or sell side.",
  volatility: "How widely the instrument's price has been moving.",
  funding_pressure: "The recurring funding payment that can influence leveraged positions.",
  open_interest_change: "Whether outstanding derivatives contracts are rising or falling.",
  liquidation_pressure: "Forced position closures observed in the market data.",
  basis: "The price difference between related spot and derivatives markets.",
};

type PercentageWidth = `${number}%`;

function percentageWidth(value: number, total: number): PercentageWidth {
  if (!Number.isFinite(value) || !Number.isFinite(total) || total <= 0) return "0%";
  const percentage = Math.max(0, Math.min(100, (value / total) * 100));
  return `${percentage}%`;
}

function FeatureSpace({ decision }: { decision: QoinVectorDecision | null }) {
  const labels = QOIN_FEATURE_SHORT_NAMES;
  const rawValues = QOIN_FEATURE_NAMES.map((name) => decision?.features?.[name]);
  const values = rawValues.map((value) => value == null ? null : Math.max(-1, Math.min(1, value / 3)));
  const coordinates = values.map((value, index) => {
    if (value == null) return null;
    const angle = -Math.PI / 2 + index * Math.PI * 2 / labels.length;
    const radius = 18 + value * 14;
    return (50 + Math.cos(angle) * radius) + "," + (50 + Math.sin(angle) * radius);
  });
  const completeProfile = coordinates.every((point) => point !== null);
  return <View style={styles.featureSpacePanel}>
    <Text style={styles.attentionTitle}>Seven-force feature space</Text>
    <Text style={styles.attentionCaption}>Normalized engine inputs · not a learned embedding</Text>
    <Svg viewBox="0 0 100 100" width="100%" height={190}>
      {[14,24,34].map((radius) => <Polygon key={radius} points={labels.map((_,i) => { const a=-Math.PI/2+i*Math.PI*2/labels.length; return (50+Math.cos(a)*radius)+","+(50+Math.sin(a)*radius); }).join(" ")} fill="none" stroke="#2B3139" strokeWidth=".5" />)}
      {labels.map((label,i) => { const a=-Math.PI/2+i*Math.PI*2/labels.length; return <React.Fragment key={label}><Line x1="50" y1="50" x2={50+Math.cos(a)*35} y2={50+Math.sin(a)*35} stroke="#2B3139" strokeWidth=".5" /><SvgText x={50+Math.cos(a)*43} y={50+Math.sin(a)*43} fill="#848E9C" fontSize="4.5" fontFamily="DMSans_400Regular" textAnchor="middle">{label}</SvgText></React.Fragment>; })}
      {completeProfile ? <Polygon points={coordinates.join(" ")} fill="#F0B90B" fillOpacity=".16" stroke="#F0B90B" strokeWidth="1.2" /> : <SvgText x="50" y="52" fill="#848E9C" fontSize="5" fontFamily="DMSans_400Regular" textAnchor="middle">{decision ? "INCOMPLETE INPUTS" : "NO FEATURE VECTOR"}</SvgText>}
    </Svg>
    <View style={styles.featureValues}>{QOIN_FEATURE_NAMES.map((name,index) => <View key={name} style={styles.featureValue}><Text style={styles.metricLabel}>{labels[index]}</Text><Text style={styles.metricValue}>{rawValues[index]?.toFixed(3) ?? "—"}</Text></View>)}</View>
    <Text style={styles.disclaimer}>OFI = trade buying/selling pressure · LQTY = visible order-book balance · VOL = price movement range · FUND = derivatives funding · OIΔ = change in open positions · LIQ = forced liquidations · BASIS = spot/derivatives price gap. Missing inputs stay blank.</Text>
  </View>;
}


function DecisionTracePanel({ decision }: { decision: QoinVectorDecision }) {
  const gates = decision.diagnostics;
  const rows = decision.feature_trace || [];
  const gateRows: [string, boolean | undefined][] = [
    ["Spread supplied", gates?.spread_present], ["Spread within limit", gates?.spread_within_limit], ["Quote fresh", gates?.spread_fresh],
    ["Alignment threshold", gates?.alignment_passed], ["Magnitude threshold", gates?.magnitude_passed],
    ["Angular threshold", gates?.angle_passed],
  ];
  return <View style={styles.tracePanel}>
    <Text style={styles.attentionTitle}>Decision trace · nothing hidden</Text>
    <Text style={styles.attentionCaption}>Exact calculations and parameters for {decision.strategy_version || "this decision"}</Text>
    {decision.input_event ? <View style={styles.traceSource}>
      <Text style={styles.engineLabel}>Trigger event · {decision.input_event.event_type} · {decision.input_event.venue}</Text>
      <Text style={styles.traceValue}>{decision.input_event.event_id}</Text>
      <Text style={styles.attentionCaption}>{new Date(decision.input_event.event_ts_ms).toLocaleString()} · {decision.input_event.state_event_count} accumulated events</Text>
    </View> : null}
    <ScrollView horizontal showsHorizontalScrollIndicator>
      <View>
        <View style={styles.traceTableRow}>
          {["Feature","Raw","Transform","Scale","Normalized","Clamped","Bull term","Bear term","OI interaction"].map((label) => <Text key={label} style={[styles.traceCell,styles.traceHead]}>{label}</Text>)}
        </View>
        {rows.map((item) => <View key={item.name} style={styles.traceTableRow}>
          {[item.name.replaceAll("_"," "),item.raw_value.toPrecision(4),item.transform,String(item.scale),item.normalized_value.toFixed(4),item.clamped_value.toFixed(4),item.bullish_weighted_term.toFixed(4),item.bearish_weighted_term.toFixed(4),item.interaction_contribution?.toFixed(4) ?? "—"].map((value,index) => <Text key={index} style={styles.traceCell}>{value}</Text>)}
        </View>)}
      </View>
    </ScrollView>
    <View style={styles.traceGateGrid}>
      {gateRows.map(([label,value]) => <View key={label} style={styles.traceGate}>
        <Text style={styles.engineLabel}>{label}</Text><Text style={styles.engineValue}>{value == null ? "Not reported" : value ? "PASS" : "FAIL"}</Text>
      </View>)}
    </View>
    <Text style={styles.disclaimer}>Angle {decision.angle_degrees?.toFixed(4) ?? "—"}° · angle limit {gates?.angle_limit_radians?.toFixed(4) ?? "—"} rad · score limit {gates?.signal_threshold ?? "—"} · spread limit {gates?.spread_limit_bps ?? "—"} bps. {decision.reason || ""}</Text>
    <Text style={styles.traceSubhead}>Raw inputs (null means not supplied)</Text>
    <Text selectable style={styles.traceJson}>{JSON.stringify({ ...decision.raw_inputs, liquidation_side: decision.liquidation_side }, null, 2)}</Text>
    <Text style={styles.traceSubhead}>Exact strategy parameter snapshot</Text>
    <Text selectable style={styles.traceJson}>{JSON.stringify(decision.strategy_parameters || null, null, 2)}</Text>
    <Text style={styles.traceSubhead}>Complete serialized decision</Text>
    <Text selectable style={styles.traceJson}>{JSON.stringify(decision, null, 2)}</Text>
  </View>;
}


function historicalProviderId(provider: string, venue: string): string {
  const id = provider.trim().toLowerCase();
  const venueId = venue.trim().toLowerCase();
  if (id.includes("exness")) return "exness";
  if (id.includes("alpaca")) return "alpaca";
  if (id.includes("binance") && (id.includes("coinm") || venueId.includes("coin-m"))) return "binance_coinm";
  if (id.includes("binance") && (id.includes("spot") || venueId.includes("spot"))) return "binance_spot";
  if (id.includes("binance")) return "binance_usdm";
  return id;
}

function backtestAssetClass(market: string, mode: "Archive" | "Forex" | "Stocks" | "Derivatives"): string {
  const value = (market + " " + mode).toLowerCase();
  if (/forex|foreign.?exchange|\bfx\b/.test(value)) return "forex";
  if (/stock|equity|equities|etf/.test(value)) return "stocks";
  if (/crypto|digital asset|spot/.test(value)) return "crypto_spot";
  return "derivatives";
}

function MobileBacktestPanel({ symbol, venue, provider, market, mode, authenticated, onRequireAuth, onOpenDecision }: {
  symbol: string; venue: string; provider: string; market: string;
  algorithmId: string; algorithmVersion: string; algorithmName: string;
  mode: "Archive" | "Forex" | "Stocks" | "Derivatives";
  authenticated: boolean; onRequireAuth: () => void; onOpenDecision: (runId:string,decisionId:string) => void;
}) {
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [providers, setProviders] = useState<QoinHistoricalBacktestProvider[]>([]);
  const [providerId, setProviderId] = useState(historicalProviderId(provider, venue));
  const [accounts, setAccounts] = useState<Array<{broker_id:string;account_id:string;account_name?:string}>>([]);
  const [accountId, setAccountId] = useState("");
  const [sessions, setSessions] = useState<QoinBacktestSession[]>([]);
  const [session, setSession] = useState<QoinBacktestSession | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("Loading supported historical providers…");
  const [error, setError] = useState("");
  const [runSummary, setRunSummary] = useState<Record<string, unknown> | null>(null);
  const [equity, setEquity] = useState<Array<Record<string, unknown>>>([]);
  const [trades, setTrades] = useState<Array<Record<string, unknown>>>([]);
  const [decisions, setDecisions] = useState<Array<Record<string, unknown>>>([]);
  const [replayCursors, setReplayCursors] = useState<{equity:string|null;trades:string|null;decisions:string|null}>({equity:null,trades:null,decisions:null});
  const [replayMore, setReplayMore] = useState<{equity:boolean;trades:boolean;decisions:boolean}>({equity:false,trades:false,decisions:false});
  const [replayBusy, setReplayBusy] = useState(false);
  const [trainDays, setTrainDays] = useState("30");
  const [evaluateDays, setEvaluateDays] = useState("7");
  const [stepDays, setStepDays] = useState("7");
  const [holdoutDays, setHoldoutDays] = useState("7");
  const [foldCount, setFoldCount] = useState("3");
  const [carryState, setCarryState] = useState(false);
  const [feeValues, setFeeValues] = useState("5,10,15,20");
  const [walkForwardRunId, setWalkForwardRunId] = useState("");
  const [walkForwardStatus, setWalkForwardStatus] = useState<QoinWalkForwardStatus | null>(null);
  const [feeSweepRunId, setFeeSweepRunId] = useState("");
  const [feeSweepStatus, setFeeSweepStatus] = useState<QoinFeeSweepStatus | null>(null);
  const [analysisBusy, setAnalysisBusy] = useState(false);
  const assetClass = backtestAssetClass(market, mode);
  const selectedProvider = providers.find(item => item.id === providerId) ?? null;
  const accountRequired = selectedProvider?.requires_account === true;
  const eligibleAccounts = accounts.filter(account => account.broker_id === providerId);
  const terminal = !session || ["completed", "failed", "cancelled"].includes(session.status);

  const refreshHistory = async () => {
    if (!authenticated) return;
    try {
      const result = await getQoinBacktestSessions();
      setSessions(result.items);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Backtest history is unavailable.");
    }
  };

  useEffect(() => {
    setProviderId(historicalProviderId(provider, venue));
    setSession(null);
    setError("");
  }, [provider, symbol, venue]);

  useEffect(() => {
    if (!authenticated) return;
    let active = true;
    setLoading(true);
    Promise.all([getQoinHistoricalBacktestProviders(), getQoinBrokerAccountPurposeSelections(), getQoinBacktestSessions()])
      .then(([providerResult, purposeResult, historyResult]) => {
        if (!active) return;
        const supported = providerResult.providers.filter(item => item.historical && item.asset_classes.some(value => {
          const normalized = value.toLowerCase();
          return normalized === assetClass || (assetClass === "derivatives" && /derivative|future|option|perpetual|swap/.test(normalized));
        }));
        setProviders(supported);
        const selection = purposeResult.items.find(item => item.purpose === "backtest_data");
        setAccounts(selection?.accounts ?? []);
        setSessions(historyResult.items);
        const preferred = supported.some(item => item.id === historicalProviderId(provider, venue))
          ? historicalProviderId(provider, venue) : supported[0]?.id ?? "";
        setProviderId(preferred);
        const firstAccount = (selection?.accounts ?? []).find(account => account.broker_id === preferred);
        setAccountId(firstAccount?.account_id ?? "");
        setStatus(supported.length ? "Historical provider inventory loaded." : "No supported historical provider is available for this instrument class.");
      })
      .catch(reason => { if (active) { setError(reason instanceof Error ? reason.message : "Historical provider inventory is unavailable."); setStatus("Provider inventory unavailable."); } })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [authenticated, assetClass, provider, venue]);

  useEffect(() => {
    if (!session || terminal) return;
    let active = true;
    const poll = async () => {
      try {
        const next = await getQoinBacktestSession(session.session_id);
        if (active) {
          setSession(next);
          setSessions(current => [next, ...current.filter(item => item.session_id !== next.session_id)]);
          setStatus("Backtest session · " + next.status);
        }
      } catch (reason) {
        if (active) setError(reason instanceof Error ? reason.message : "Backtest session refresh failed.");
      }
    };
    const timer = setInterval(() => void poll(), 2000);
    void poll();
    return () => { active = false; clearInterval(timer); };
  }, [session?.session_id, session?.status, terminal]);

  const run = async () => {
    if (!authenticated) { onRequireAuth(); return; }
    const startMs = Date.parse(from);
    const endMs = Date.parse(to);
    if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || startMs <= 0 || endMs <= startMs) {
      setError("Enter a valid bounded start and end date.");
      return;
    }
    if (!selectedProvider || !selectedProvider.historical) {
      setError("The selected provider has no supported historical adapter.");
      return;
    }
    if (accountRequired && !accountId) {
      setError("Select an account saved for the backtest_data purpose in Broker settings.");
      return;
    }
    setBusy(true);
    setError("");
    setSession(null);
    try {
      let request: Record<string, unknown>;
      if (providerId === "exness") {
        if (assetClass !== "forex") throw new Error("Exness historical backtests support forex instruments only.");
        request = { account_id: accountId, instrument: symbol, asset_class: "forex", timeframe: "M1", from_ms: startMs, to_ms: endMs, max_events: 250000, window_minutes: 5 };
      } else {
        request = { symbol, from_ms: startMs, to_ms: endMs, max_events: 250000, window_minutes: 5 };
      }
      const created = await startQoinBacktestSession(providerId, request, 60);
      const next = await getQoinBacktestSession(created.session_id);
      setSession(next);
      setSessions(current => [next, ...current.filter(item => item.session_id !== next.session_id)]);
      setStatus("Backtest session queued. Waiting for backend progress.");
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Backtest could not be started.");
    } finally {
      setBusy(false);
    }
  };

  const stop = async () => {
    if (!session || terminal) return;
    setBusy(true);
    setError("");
    try {
      await cancelQoinBacktestSession(session.session_id);
      const next = await getQoinBacktestSession(session.session_id);
      setSession(next);
      setStatus("Cancellation requested; waiting for backend confirmation.");
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Backtest cancellation failed.");
    } finally {
      setBusy(false);
    }
  };

  const latest = session?.latest_result;
  const runId = latest?.run.run_id ?? "";
  const diagnosticMetrics = (runSummary?.aggregate_metrics && typeof runSummary.aggregate_metrics === "object" ? (runSummary.aggregate_metrics as Record<string, unknown>).diagnostics : null) as Record<string, unknown> | null;
  const reloadReplay = async () => {
    if (!runId) return;
    setReplayBusy(true);
    setError("");
    try {
      const [summary, eq, fill, decisionPage] = await Promise.all([
        getQoinBacktestRunSummary(runId),
        getQoinBacktestEquity(runId, { limit: 100 }),
        getQoinBacktestTrades(runId, { limit: 100 }),
        getQoinBacktestDecisions(runId, { limit: 100 }),
      ]);
      setRunSummary(summary);
      setEquity((((eq as unknown as { points?: unknown[] }).points) ?? []) as Array<Record<string, unknown>>);
      setTrades((((fill as unknown as { trades?: unknown[] }).trades) ?? []) as Array<Record<string, unknown>>);
      setDecisions((((decisionPage as unknown as { decisions?: unknown[] }).decisions) ?? []) as Array<Record<string, unknown>>);
      setReplayCursors({ equity: eq.next_cursor, trades: fill.next_cursor, decisions: decisionPage.next_cursor });
      setReplayMore({ equity: eq.has_more, trades: fill.has_more, decisions: decisionPage.has_more });
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Persisted replay diagnostics are unavailable.");
    } finally {
      setReplayBusy(false);
    }
  };
  const loadReplayMore = async (kind: "equity" | "trades" | "decisions") => {
    if (!runId || !replayCursors[kind] || replayBusy) return;
    setReplayBusy(true);
    try {
      const page = kind === "equity"
        ? await getQoinBacktestEquity(runId, { cursor: replayCursors.equity ?? undefined, limit: 100 })
        : kind === "trades"
          ? await getQoinBacktestTrades(runId, { cursor: replayCursors.trades ?? undefined, limit: 100 })
          : await getQoinBacktestDecisions(runId, { cursor: replayCursors.decisions ?? undefined, limit: 100 });
      const pageData = page as unknown as { points?: unknown[]; trades?: unknown[]; decisions?: unknown[] };
      const items = ((kind === "equity" ? pageData.points : kind === "trades" ? pageData.trades : pageData.decisions) ?? []) as Array<Record<string, unknown>>;
      if (kind === "equity") setEquity(current => [...current, ...items]);
      else if (kind === "trades") setTrades(current => [...current, ...items]);
      else setDecisions(current => [...current, ...items]);
      setReplayCursors(current => ({ ...current, [kind]: page.next_cursor }));
      setReplayMore(current => ({ ...current, [kind]: page.has_more }));
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Replay page could not be loaded.");
    } finally {
      setReplayBusy(false);
    }
  };
  useEffect(() => {
    if (!runId) {
      setRunSummary(null); setEquity([]); setTrades([]); setDecisions([]);
      setReplayCursors({equity:null,trades:null,decisions:null});
      setReplayMore({equity:false,trades:false,decisions:false});
      return;
    }
    void reloadReplay();
  }, [runId]);
  useEffect(() => {
    if (!walkForwardRunId) return;
    let active = true;
    const poll = async () => {
      try { const value = await getQoinBacktestWalkForwardStatus(walkForwardRunId); if (active) setWalkForwardStatus(value); }
      catch (reason) { if (active) setError(reason instanceof Error ? reason.message : "Walk-forward status unavailable."); }
    };
    void poll();
    const timer = setInterval(() => void poll(), 2500);
    return () => { active = false; clearInterval(timer); };
  }, [walkForwardRunId]);
  useEffect(() => {
    if (!feeSweepRunId) return;
    let active = true;
    const poll = async () => {
      try { const value = await getQoinBacktestFeeSweepStatus(feeSweepRunId); if (active) setFeeSweepStatus(value); }
      catch (reason) { if (active) setError(reason instanceof Error ? reason.message : "Fee-sweep status unavailable."); }
    };
    void poll();
    const timer = setInterval(() => void poll(), 2500);
    return () => { active = false; clearInterval(timer); };
  }, [feeSweepRunId]);
  const runAnalysis = async (kind: "walk-forward" | "fee-sweep") => {
    if (!authenticated) { onRequireAuth(); return; }
    if (!latest || !runId || !session || !selectedProvider) { setError("Complete a simulated backtest before running additional analysis."); return; }
    const startMs = Date.parse(from), endMs = Date.parse(to);
    const train = Number(trainDays), evaluate = Number(evaluateDays), step = Number(stepDays), holdout = Number(holdoutDays), folds = Number(foldCount);
    if (![startMs,endMs].every(Number.isFinite) || endMs <= startMs || ![train,evaluate,step,holdout,folds].every(Number.isInteger) || train < 1 || evaluate < 1 || step < 1 || holdout < 1 || folds < 2 || folds > 20) {
      setError("Check the date range and chronological fold configuration."); return;
    }
    const holdoutStart = endMs - holdout * 86_400_000;
    if (holdoutStart <= startMs) { setError("The hold-out period must leave an earlier in-sample period."); return; }
    const request: Record<string, unknown> = { ...(session.request ?? {}), symbol, from_ms: startMs, to_ms: endMs };
    const feeThresholds = feeValues.split(",").map(value => Number(value.trim())).filter(value => Number.isFinite(value) && value >= 0 && value <= 500);
    if (kind === "fee-sweep" && (!feeThresholds.length || feeThresholds.length > 20)) { setError("Enter between 1 and 20 fee values from 0 to 500 basis points."); return; }
    setAnalysisBusy(true); setError("");
    try {
      if (kind === "walk-forward") {
        const result = await startQoinBacktestWalkForward({
          run_id: runId, provider: providerId, request, session_id: session.session_id,
          config: { from_ms: startMs, to_ms: endMs, train_ms: train * 86_400_000, evaluate_ms: evaluate * 86_400_000, step_ms: step * 86_400_000, holdout_ms: holdout * 86_400_000, folds, carry_state: carryState },
        });
        setWalkForwardRunId(result.run_id);
        setWalkForwardStatus({ run_id: result.run_id, status: "queued" });
      } else {
        const result = await runQoinBacktestFeeSweep({
          run_id: runId, provider: providerId, request, session_id: session.session_id,
          config: { thresholds: feeThresholds, max_trials: feeThresholds.length }, holdout_start_ms: holdoutStart,
        });
        setFeeSweepRunId(result.run_id);
        setFeeSweepStatus({ run_id: result.run_id, status: "queued" });
      }
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Backtest analysis could not be started.");
    } finally { setAnalysisBusy(false); }
  };
  return <View style={styles.mobileBacktest}>
    <Text style={styles.attentionTitle}>Backtest · simulated only</Text>
    <Text style={styles.attentionCaption}>Selected instrument: {symbol} · {assetClass}. No live orders are submitted by this workflow.</Text>
    <View style={styles.backtestInputs}>
      {[[ "Start date · YYYY-MM-DD", from, setFrom ], [ "End date · YYYY-MM-DD", to, setTo ]].map(([label, value, setter]) => (
        <View key={label as string} style={styles.backtestInputWrap}>
          <Text style={styles.engineLabel}>{label as string}</Text>
          <TextInput accessibilityLabel={label as string} value={value as string} onChangeText={setter as (value:string)=>void} autoCapitalize="none" style={styles.backtestInput} placeholder="YYYY-MM-DD" />
        </View>
      ))}
    </View>
    <Text style={styles.engineLabel}>Historical provider</Text>
    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
      {providers.map(item => <Pressable key={item.id} disabled={busy || !terminal} onPress={() => { setProviderId(item.id); const account = accounts.find(candidate => candidate.broker_id === item.id); setAccountId(account?.account_id ?? ""); }} style={{ paddingVertical: 7, paddingHorizontal: 8, opacity: providerId === item.id ? 1 : 0.65 }}>
        <Text style={{ color: providerId === item.id ? "#F0B90B" : "#848E9C", fontSize: 10, fontWeight: "700" }}>{item.name}</Text>
      </Pressable>)}
    </View>
    {accountRequired ? <View style={{ gap: 5 }}>
      <Text style={styles.engineLabel}>Backtest data account</Text>
      {eligibleAccounts.length ? eligibleAccounts.map(account => <Pressable key={account.account_id} disabled={busy || !terminal} onPress={() => setAccountId(account.account_id)} style={{ paddingVertical: 7 }}>
        <Text style={{ color: accountId === account.account_id ? "#F0B90B" : "#848E9C", fontSize: 10 }}>{account.account_name || account.account_id} · {account.account_id}</Text>
      </Pressable>) : <Text style={styles.disclaimer}>No account is assigned to this provider under the backtest_data purpose. Select it in Broker settings first.</Text>}
    </View> : null}
    <Pressable onPress={() => void run()} disabled={busy || loading || !terminal || !selectedProvider} style={[styles.backtestRun, (busy || loading || !terminal || !selectedProvider) && styles.backtestDisabled]}>
      <Text style={styles.backtestRunText}>{busy ? "Working…" : loading ? "Loading providers…" : "Start simulated backtest"}</Text>
    </Pressable>
    {session && !terminal ? <Pressable onPress={() => void stop()} disabled={busy} style={styles.backtestRun}><Text style={styles.backtestRunText}>Stop backtest</Text></Pressable> : null}
    <Text accessibilityLiveRegion="polite" style={styles.disclaimer}>{status}</Text>
    {error ? <Text accessibilityRole="alert" style={styles.disclaimer}>{error}</Text> : null}
    {session ? <View style={styles.backtestMetrics}>
      {[[ "Session", session.status ], [ "Checkpoints", String(session.checkpoint_index) + "/" + String(session.checkpoint_count) ], [ "Events", String(latest?.events_processed ?? session.checkpoints[session.checkpoints.length - 1]?.events_processed ?? "—") ], [ "Windows", String(latest?.windows_processed ?? session.checkpoints[session.checkpoints.length - 1]?.windows_processed ?? "—") ]].map(([label, value]) => <View key={label} style={styles.backtestMetric}><Text style={styles.engineLabel}>{label}</Text><Text style={styles.engineValue}>{value}</Text></View>)}
    </View> : null}
    {latest ? <>
      <View style={styles.backtestMetrics}>
        {[[ "Valid windows", String(latest.valid_windows) ], [ "Simulated trades", String(latest.execution.trade_count) ], [ "Net P/L", String(latest.execution.net_pnl) ], [ "Max drawdown", String(latest.execution.max_drawdown_pct) + "%" ], [ "Fees", String(latest.execution.fees_paid) ], [ "Slippage", String(latest.execution.slippage_paid) ]].map(([label, value]) => <View key={label} style={styles.backtestMetric}><Text style={styles.engineLabel}>{label}</Text><Text style={styles.engineValue}>{value}</Text></View>)}
      </View>
      {latest.decisions.slice(-30).map((decision,index) => <View key={decision.decision_at_ms + ":" + index} style={styles.backtestFill}><Text style={styles.newsMeta}>{new Date(decision.decision_at_ms).toLocaleString()} · {decision.action.toUpperCase()}</Text><Text style={styles.engineValue}>Score {decision.score == null ? "—" : decision.score.toFixed(5)}</Text></View>)}
    </> : null}
    {latest && runId ? <View style={{ gap: 8, marginTop: 10 }}>
      <View style={{ flexDirection: "row", justifyContent: "space-between", alignItems: "center" }}>
        <Text style={styles.attentionTitle}>Persisted replay & diagnostics</Text>
        <Pressable disabled={replayBusy} onPress={() => void reloadReplay()}><Text style={styles.backtestRunText}>{replayBusy ? "Loading…" : "Refresh replay"}</Text></Pressable>
      </View>
      <Text style={styles.disclaimer}>Run {runId} · {latest.run.data_mode} data · simulated execution only · {latest.execution.orders_submitted ? "Unexpected order flag" : "orders_submitted=false"}</Text>
      {diagnosticMetrics ? <View style={styles.backtestMetrics}>
        {(["sortino_ratio","calmar_ratio","average_win","average_loss","expectancy_per_exit_order","average_exposure_pct","turnover","cost_share_of_gross_pnl_pct","longest_drawdown_duration_ms","brier_score"] as const).map(key => <View key={key} style={styles.backtestMetric}><Text style={styles.engineLabel}>{key.replaceAll("_"," ")}</Text><Text style={styles.engineValue}>{typeof diagnosticMetrics[key] === "number" ? Number(diagnosticMetrics[key]).toFixed(3) : "—"}</Text></View>)}
      </View> : <Text style={styles.disclaimer}>No diagnostics summary returned yet.</Text>}
      {diagnosticMetrics?.calibration_status ? <Text style={styles.disclaimer}>{String(diagnosticMetrics.calibration_status)}</Text> : null}
      <Text style={styles.engineLabel}>Equity replay · {equity.length} stored points</Text>
      {equity.slice(-24).map((point,index) => <View key={String(point.ts_ms ?? index)} style={styles.backtestFill}><Text style={styles.newsMeta}>{typeof point.ts_ms === "number" ? new Date(point.ts_ms).toLocaleString() : "—"}</Text><Text style={styles.engineValue}>Equity {String(point.equity ?? "—")} · Exposure {String(point.exposure_pct ?? "—")}%</Text></View>)}
      {replayMore.equity ? <Pressable disabled={replayBusy} onPress={() => void loadReplayMore("equity")}><Text style={styles.backtestRunText}>Load more equity</Text></Pressable> : null}
      <Text style={styles.engineLabel}>Trade replay · {trades.length} fills</Text>
      {trades.slice(-20).map((trade,index) => <View key={String(trade.order_id ?? trade.event_id ?? index)} style={styles.backtestFill}><Text style={styles.newsMeta}>{String(trade.action ?? trade.side ?? "—")} · {typeof trade.ts_ms === "number" ? new Date(trade.ts_ms).toLocaleString() : "—"}</Text><Text style={styles.engineValue}>Price {String(trade.price ?? "—")} · Quantity {String(trade.quantity ?? "—")} · P/L {String(trade.realized_pnl ?? "—")}</Text></View>)}
      {replayMore.trades ? <Pressable disabled={replayBusy} onPress={() => void loadReplayMore("trades")}><Text style={styles.backtestRunText}>Load more trades</Text></Pressable> : null}
      <Text style={styles.engineLabel}>Decision replay · {decisions.length} records</Text>
      {decisions.slice(-20).map((decision,index) => <Pressable key={String(decision.decision_event_id ?? decision.decision_at_ms ?? index)} onPress={() => onOpenDecision(runId,String(decision.decision_event_id ?? ""))} style={styles.backtestFill}><Text style={styles.newsMeta}>{typeof decision.decision_at_ms === "number" ? new Date(decision.decision_at_ms).toLocaleString() : "—"} · {String(decision.action ?? "WAIT")}</Text><Text style={styles.engineValue}>Score {String(decision.score ?? "—")} · Warm-up {String(decision.warmup_complete ?? "—")} · Next window {String(decision.realized_next_window_direction ?? "pending")} · Open Mechanics →</Text></Pressable>)}
      {replayMore.decisions ? <Pressable disabled={replayBusy} onPress={() => void loadReplayMore("decisions")}><Text style={styles.backtestRunText}>Load more decisions</Text></Pressable> : null}
      <View style={{ gap: 6, marginTop: 8 }}>
        <Text style={styles.attentionTitle}>Chronological walk-forward & fee sensitivity</Text>
        <Text style={styles.disclaimer}>Training and fee trials use only the in-sample portion. The final hold-out remains separate and cannot authorize live promotion.</Text>
        {[[ "Training days", trainDays, setTrainDays ], [ "Evaluation days", evaluateDays, setEvaluateDays ], [ "Step days", stepDays, setStepDays ], [ "Hold-out days", holdoutDays, setHoldoutDays ], [ "Fold count", foldCount, setFoldCount ]].map(([label,value,setter]) => <View key={label as string} style={styles.backtestInputWrap}><Text style={styles.engineLabel}>{label as string}</Text><TextInput accessibilityLabel={label as string} value={value as string} onChangeText={setter as (value:string)=>void} keyboardType="number-pad" style={styles.backtestInput}/></View>)}
        <Pressable accessibilityRole="button" onPress={() => setCarryState(value => !value)} style={{ paddingVertical: 6 }}><Text style={styles.engineValue}>Carry learner state across folds: {carryState ? "ON" : "OFF"}</Text></Pressable>
        <Text style={styles.engineLabel}>Fee sweep values · basis points</Text>
        <TextInput accessibilityLabel="Fee sweep values in basis points" value={feeValues} onChangeText={setFeeValues} autoCapitalize="none" style={styles.backtestInput}/>
        <Pressable disabled={analysisBusy || !terminal} onPress={() => void runAnalysis("walk-forward")} style={[styles.backtestRun,(analysisBusy || !terminal)&&styles.backtestDisabled]}><Text style={styles.backtestRunText}>{analysisBusy ? "Working…" : "Run walk-forward validation"}</Text></Pressable>
        {walkForwardStatus ? <View style={styles.backtestFill}><Text style={styles.engineValue}>Walk-forward · {walkForwardStatus.status} · {walkForwardStatus.progress?.completed_folds ?? 0}/{walkForwardStatus.progress?.total_folds ?? 0} folds</Text><Text selectable style={styles.newsMeta}>{JSON.stringify(walkForwardStatus.result ?? walkForwardStatus.error ?? {})}</Text></View> : null}
        <Pressable disabled={analysisBusy || !terminal} onPress={() => void runAnalysis("fee-sweep")} style={[styles.backtestRun,(analysisBusy || !terminal)&&styles.backtestDisabled]}><Text style={styles.backtestRunText}>{analysisBusy ? "Working…" : "Run in-sample fee sweep"}</Text></Pressable>
        {feeSweepStatus ? <View style={styles.backtestFill}><Text style={styles.engineValue}>Fee sweep · {feeSweepStatus.status} · {feeSweepStatus.progress?.completed_trials ?? 0}/{feeSweepStatus.progress?.total_trials ?? 0} trials</Text><Text style={styles.newsMeta}>Chosen fee: {String(feeSweepStatus.chosen_threshold ?? "—")} bps</Text></View> : null}
      </View>
    </View> : null}
    <View style={{ gap: 6, marginTop: 8 }}>
      <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
        <Text style={styles.attentionTitle}>Backtest session history</Text>
        <Pressable disabled={loading} onPress={() => void refreshHistory()}><Text style={styles.backtestRunText}>Refresh</Text></Pressable>
      </View>
      {sessions.filter(item => item.request?.symbol === symbol || item.request?.instrument === symbol).length ? sessions.filter(item => item.request?.symbol === symbol || item.request?.instrument === symbol).slice(0, 10).map(item => <Pressable key={item.session_id} onPress={() => { setSession(item); setStatus("Loaded saved session " + item.session_id); }} style={{ paddingVertical: 7 }}>
        <Text style={styles.engineValue}>{item.provider} · {item.status}</Text>
        <Text style={styles.newsMeta}>{new Date(item.started_at_ms).toLocaleString()} · {item.checkpoint_index}/{item.checkpoint_count} checkpoints</Text>
      </Pressable>) : <Text style={styles.disclaimer}>No persisted sessions were returned for this instrument.</Text>}
    </View>
  </View>;
}
function MobileBrokerCollectionPanel() {
  const [directory,setDirectory]=useState<Array<{id:string;name:string;kind:string;status:string;selectable:boolean;minimumDeposit?:string;fundingStatus?:string}>>([]);
  const [catalogueStatus,setCatalogueStatus]=useState<"loading"|"ready"|"empty"|"error">("loading");
  const [selected,setSelected]=useState<string[]>([]);
  const [capital,setCapital]=useState("200");
  const [currency,setCurrency]=useState("KES");
  const [preferencesReady,setPreferencesReady]=useState(false);
  const [readiness,setReadiness]=useState<{selected_count:number;execution_ready_count:number;connected_account_count:number;can_submit:boolean;dispatch_enabled:boolean;message:string;blockers:string[]}|null>(null);
  useEffect(()=>{
    let active=true;
    void getQoinBrokerCatalogue().then((catalogue)=>{if(active){const entries=catalogue.items.map((broker)=>({id:broker.id,name:broker.name,kind:broker.provider_kind==="exchange"?"Crypto exchange":"Forex broker",status:"Qoin "+broker.execution_status.replaceAll("_"," "),selectable:broker.selectable,minimumDeposit:broker.published_minimum_deposit,fundingStatus:broker.kes_200_funding_status}));setDirectory(entries);setCatalogueStatus(entries.length?"ready":"empty");}}).catch(()=>{if(active)setCatalogueStatus("error");});
    void AsyncStorage.getItem("qoin:broker-routing-preferences").then((raw)=>{
      if(!active||!raw)return;
      try{const parsed:unknown=JSON.parse(raw);if(Array.isArray(parsed))setSelected(parsed.filter((id):id is string=>typeof id==="string").slice(0,20));}catch{/* Ignore invalid local preference data. */}
    }).catch(()=>undefined).then(async()=>{try{const remote=await getQoinBrokerSelections();if(active&&remote.length)setSelected(remote);}catch{/* Guest users retain device-local preferences. */}}).finally(()=>{if(active)setPreferencesReady(true);});
    return()=>{active=false;};
  },[]);
  useEffect(()=>{if(preferencesReady){void AsyncStorage.setItem("qoin:broker-routing-preferences",JSON.stringify(selected)).catch(()=>undefined);void saveQoinBrokerSelections(selected).catch(()=>undefined);}},[selected,preferencesReady]);
  useEffect(()=>{
    let active=true;
    void getQoinBrokerReadiness(selected).then((result)=>{if(active)setReadiness(result);}).catch(()=>{if(active)setReadiness(null);});
    return()=>{active=false;};
  },[selected]);
  const amount=Number(capital),valid=Number.isFinite(amount)&&amount>0;
  const perAccount=valid&&selected.length?amount/selected.length:null;
  return <View style={{gap:11,padding:14,borderWidth:0,borderColor:"transparent",borderRadius:0,backgroundColor:"transparent"}}>
    <View style={{flexDirection:"row",justifyContent:"space-between",gap:8,alignItems:"center"}}><View style={{flex:1,gap:4}}><Text style={styles.kicker}>EXECUTION VENUES</Text><Text style={styles.newsTitle}>Broker collection</Text><Text style={styles.noteCopy}>Choose providers returned by Qoin’s broker catalogue. This list records provider preferences only; account linking, credential entry and subaccount discovery are managed in Broker & trading settings.</Text></View><Text style={styles.coverageStatus}>{selected.length}/20</Text></View>
    {catalogueStatus==="loading"?<Text style={styles.noteCopy}>Loading broker catalogue…</Text>:catalogueStatus==="error"?<Text accessibilityRole="alert" style={styles.noteCopy}>Broker catalogue unavailable. No static provider list is substituted.</Text>:catalogueStatus==="empty"?<Text style={styles.noteCopy}>The backend returned no available broker providers.</Text>:directory.map((broker)=><View key={broker.id} style={{gap:6,paddingVertical:10,borderTopWidth:0,borderTopColor:"transparent"}}>
      <View style={{flexDirection:"row",alignItems:"center",justifyContent:"space-between",gap:8}}><View style={{flex:1,gap:3}}><Text style={{color: "#EAECEF",fontSize:12,fontWeight:"800"}}>{broker.name}</Text><Text style={{color: "#848E9C",fontSize:8}}>{broker.kind}</Text></View>
        {broker.selectable?<Pressable accessibilityRole="button" accessibilityState={{selected:selected.includes(broker.id)}} onPress={()=>setSelected((current)=>current.includes(broker.id)?current.filter((id)=>id!==broker.id):current.length<20?[...current,broker.id]:current)} style={{paddingVertical:7,paddingHorizontal:12,borderRadius:20,backgroundColor:selected.includes(broker.id)?"rgba(240,185,11,0.12)":"rgba(240,185,11,0.08)"}}><Text style={{color:selected.includes(broker.id)?"#F0B90B":"#F0B90B",fontSize:9,fontWeight:"800"}}>{selected.includes(broker.id)?"Selected":"Select"}</Text></Pressable>:<Text style={{color: "#848E9C",fontSize:8,fontWeight:"800"}}>DATA ONLY</Text>}
      </View>
      <Text style={{color: "#848E9C",fontSize:9,lineHeight:14}}>{broker.status}</Text>
      {broker.minimumDeposit?<Text style={{color: "#848E9C",fontSize:8}}>Published minimum: {broker.minimumDeposit}</Text>:null}
      {broker.fundingStatus?<Text style={{color: "#848E9C",fontSize:8}}>KSh 200 target: {broker.fundingStatus.replaceAll("_"," ")}</Text>:null}
    </View>)}
    <View accessibilityLiveRegion="polite" style={{gap:5,padding:11,borderRadius:0,backgroundColor:"transparent"}}><Text style={styles.engineLabel}>TRADE CONNECTION STATUS</Text><Text style={styles.engineValue}>{readiness?`${readiness.connected_account_count} connected · ${readiness.execution_ready_count}/${readiness.selected_count} ready · ${readiness.dispatch_enabled?"Dispatch enabled":"Dispatch blocked"}`:"Checking selected providers…"}</Text><Text style={styles.coverageDisclaimer}>{readiness?.message||"Waiting for broker readiness API."}</Text>{readiness?.blockers?.map((item)=><Text key={item} style={styles.coverageDisclaimer}>{item}</Text>)}</View>
    <View style={{gap:7,padding:11,borderRadius:0,backgroundColor:"transparent"}}>
      <Text style={styles.engineLabel}>PORTFOLIO BASE CURRENCY</Text>
      <View style={{flexDirection:"row",flexWrap:"wrap",gap:6}}>{["USD","EUR","GBP","KES","USDT"].map((value)=><Pressable key={value} onPress={()=>setCurrency(value)} style={{paddingVertical:6,paddingHorizontal:10,borderRadius:18,backgroundColor:currency===value?"#1E2329":"#1E2329",borderWidth:1,borderColor:currency===value?"#F0B90B":"#2B3139"}}><Text style={{color:currency===value?"#F0B90B":"#848E9C",fontSize:8,fontWeight:"800"}}>{value}</Text></Pressable>)}</View>
      <Text style={styles.engineLabel}>EQUAL TARGET NOTIONAL · {currency} · PREVIEW</Text>
      <TextInput value={capital} onChangeText={setCapital} keyboardType="decimal-pad" accessibilityLabel={"Portfolio notional in "+currency+" for allocation preview"} style={styles.backtestInput} placeholder="Portfolio notional"/>
      <View style={{flexDirection:"row",justifyContent:"space-between"}}><Text style={styles.attentionCaption}>Selected venue preferences</Text><Text style={styles.engineValue}>{selected.length}</Text></View>
      <View style={{flexDirection:"row",justifyContent:"space-between"}}><Text style={styles.attentionCaption}>Illustrative target per selected venue · {currency}</Text><Text style={styles.engineValue}>{perAccount==null?"—":perAccount.toLocaleString(undefined,{maximumFractionDigits:2})}</Text></View>
    </View>
    <Text style={styles.coverageDisclaimer}>{selected.length?"Signed-in preferences are saved to the user profile and checked by the backend readiness API. Account linking and server-side eligibility checks remain required.":"No execution account is connected. Select a listed adapter to save a local preference."} KSh 200 is Qoin’s target onboarding balance, not a promise that a broker accepts that deposit or can execute an order at that size. Equal split is a target notional, not a guaranteed fill. Every selected account must pass minimum, margin, risk and readiness checks or the complete plan is blocked; no account is skipped, consolidated or given another account’s share.</Text>
  </View>;
}

function MobileOperatingCyclePanel({ authenticated, accountKey, onRequireAuth }: { authenticated: boolean; accountKey: string; onRequireAuth: () => void }) {
  const [observation,setObservation]=useState("5"),[evaluation,setEvaluation]=useState("60"),[session,setSession]=useState("480");
  const [symbol,setSymbol]=useState("BTCUSDT"),[venue,setVenue]=useState("binance_usdm"),[currency,setCurrency]=useState("USDT");
  const [capital,setCapital]=useState("100"),[notional,setNotional]=useState("25"),[fee,setFee]=useState("10"),[slippage,setSlippage]=useState("5");
  const [cycle,setCycle]=useState<QoinOperatingCycleSnapshot|null>(null),[paper,setPaper]=useState<QoinPaperSessionSnapshot|null>(null);
  const [status,setStatus]=useState(""),[busy,setBusy]=useState(false);
  const loadedForUser = useRef<string | null>(null);
  useEffect(()=>{
    if(!authenticated)return;
    let active=true;
    const load=()=>Promise.all([getQoinOperatingCycle(),getQoinPaperSession()]).then(([c,p])=>{
      if(!active)return;setCycle(c);setPaper(p);
      if(loadedForUser.current!==accountKey){setObservation(String(c.config.observation_minutes));setEvaluation(String(c.config.weight_evaluation_minutes));setSession(String(c.config.session_minutes));
        const savedAccount=c.config.paper_accounts[0];if(savedAccount){setSymbol(savedAccount.symbol);setVenue(savedAccount.venue);setCurrency(savedAccount.quote_currency);setCapital(String(savedAccount.initial_cash));setNotional(String(savedAccount.notional_per_trade));setFee(String(savedAccount.fee_bps));setSlippage(String(savedAccount.slippage_bps));}else{setSymbol("BTCUSDT");setVenue("binance_usdm");setCurrency("USDT");setCapital("100");setNotional("25");setFee("10");setSlippage("5");}
        loadedForUser.current=accountKey;}
    }).catch(error=>{if(active)setStatus(error instanceof Error?error.message:"Operating cycle unavailable.");});
    void load();const timer=setInterval(()=>{void load();},5000);return()=>{active=false;clearInterval(timer);};
  },[authenticated,accountKey]);
  const account:QoinOperatingCycleConfig["paper_accounts"][number]={
    symbol:symbol.trim().toUpperCase(),venue:venue.trim(),quote_currency:currency.trim().toUpperCase(),
    initial_cash:Number(capital),notional_per_trade:Number(notional),contract_multiplier:1,quantity_step:0.000001,
    reinvest_profits:true,fee_bps:Number(fee),slippage_bps:Number(slippage),
  };
  const durations=[Number(observation),Number(evaluation),Number(session)];
  const valid=durations.every(Number.isInteger)&&durations[0]>=1&&durations[0]<=120&&durations[1]>=1&&durations[1]<=720&&durations[2]>=1&&durations[2]<=1440&&Boolean(account.symbol&&account.venue&&account.quote_currency)&&[account.initial_cash,account.notional_per_trade,account.fee_bps,account.slippage_bps].every(Number.isFinite)&&account.initial_cash>0&&account.notional_per_trade>0&&account.notional_per_trade<=account.initial_cash&&account.fee_bps>=0&&account.fee_bps<=100&&account.slippage_bps>=0&&account.slippage_bps<=100;
  const act=async(action:"configure"|"start"|"stop")=>{
    if(!authenticated){onRequireAuth();return;}
    if(action==="configure"&&!valid){setStatus("Check instrument, venue, currency, capital, notional and costs.");return;}
    setBusy(true);setStatus("");
    try{
      if(action==="configure")await configureQoinOperatingCycle({observation_minutes:Number(observation),weight_evaluation_minutes:Number(evaluation),session_minutes:Number(session),mode:"paper",paper_accounts:[account]});
      else if(action==="start")await startQoinOperatingCycle();else await stopQoinOperatingCycle();
      const [c,p]=await Promise.all([getQoinOperatingCycle(),getQoinPaperSession()]);setCycle(c);setPaper(p);
      setStatus(action==="stop"?"Cycle stopped.":action==="start"?"Paper cycle started.":"Configuration saved.");
    }catch(error){setStatus(error instanceof Error?error.message:"Operating cycle action failed.");}finally{setBusy(false);}
  };
  const fields:[[string,string,(v:string)=>void,string],[string,string,(v:string)=>void,string],[string,string,(v:string)=>void,string],[string,string,(v:string)=>void,string],[string,string,(v:string)=>void,string],[string,string,(v:string)=>void,string],[string,string,(v:string)=>void,string],[string,string,(v:string)=>void,string],[string,string,(v:string)=>void,string],[string,string,(v:string)=>void,string]]=[
    ["Observation minutes",observation,setObservation,"numeric"],["Weight evaluation minutes",evaluation,setEvaluation,"numeric"],["Paper session minutes",session,setSession,"numeric"],
    ["Engine symbol",symbol,setSymbol,"default"],["Venue ID",venue,setVenue,"default"],["Quote currency",currency,setCurrency,"default"],
    ["Starting capital",capital,setCapital,"decimal-pad"],["Entry notional",notional,setNotional,"decimal-pad"],["Fee (bps)",fee,setFee,"decimal-pad"],["Slippage (bps)",slippage,setSlippage,"decimal-pad"]
  ];
  return <View style={styles.tracePanel}>
    <Text style={styles.attentionTitle}>Operating cycle</Text><Text style={styles.attentionCaption}>Observe → evaluate weights → bounded paper session</Text>
    {!authenticated?<Pressable style={styles.backtestRun} onPress={onRequireAuth}><Text style={styles.backtestRunText}>Sign in to configure</Text></Pressable>:<>
      {fields.map(([label,value,setter,keyboard])=><View key={label} style={styles.backtestInputWrap}><Text style={styles.engineLabel}>{label}</Text><TextInput accessibilityLabel={label} value={value} onChangeText={setter} keyboardType={keyboard as "numeric"|"decimal-pad"|"default"} editable={!cycle?.active} style={styles.backtestInput}/></View>)}
      <View style={styles.traceGateGrid}>
        <Pressable disabled={busy||Boolean(cycle?.active)} onPress={()=>void act("configure")} style={styles.backtestRun}><Text style={styles.backtestRunText}>Save configuration</Text></Pressable>
        <Pressable disabled={busy||Boolean(cycle?.active)} onPress={()=>void act("start")} style={styles.backtestRun}><Text style={styles.backtestRunText}>Start paper cycle</Text></Pressable>
        <Pressable disabled={busy||!cycle?.active} onPress={()=>void act("stop")} style={styles.backtestRun}><Text style={styles.backtestRunText}>Stop cycle</Text></Pressable>
      </View>
      {cycle?<View style={styles.backtestMetrics}>{[
        ["Phase",cycle.phase.replaceAll("_"," ")],["Remaining",Math.ceil(cycle.phase_seconds_remaining/60)+" min"],["Elapsed",Math.floor(cycle.elapsed_seconds/60)+" min"],
        ["Observations",String(cycle.observations)],["Evaluations",String(cycle.signal_evaluations)],["BUY / SELL / WAIT",cycle.buy_signals+" / "+cycle.sell_signals+" / "+cycle.wait_signals],
        ["Mean alignment",cycle.mean_alignment?.toFixed(4)??"—"]
      ].map(([label,value])=><View key={label} style={styles.backtestMetric}><Text style={styles.engineLabel}>{label}</Text><Text style={styles.engineValue}>{value}</Text></View>)}</View>:null}
      {paper?.accounts?.map(a=><View key={a.venue+":"+a.symbol} style={styles.backtestFill}>
        <Text style={styles.attentionTitle}>{a.symbol} · {a.venue}</Text><Text style={styles.engineValue}>Equity {a.quote_currency} {a.equity.toFixed(2)} · Net P/L {a.net_pnl.toFixed(2)}</Text>
        <Text style={styles.disclaimer}>Cash {a.cash.toFixed(2)} · Fees {a.fees_paid.toFixed(2)} · Drawdown {a.max_drawdown_pct.toFixed(2)}% · Win rate {a.win_rate_pct.toFixed(1)}% · Entries/exits {a.entries}/{a.exits}</Text>
      </View>)}
      <Text style={styles.disclaimer}>Paper/research only. Live execution is disabled by the server contract. No broker orders are sent.</Text>
      {status?<Text accessibilityLiveRegion="polite" style={styles.disclaimer}>{status}</Text>:null}
    </>}
  </View>;
}



export function ArchiveExploreScreen({ mode, onAuthRequested, onWalletRequested, onSettingsRequested, onPositionsRequested, onHeaderVisibilityChange, onNavigateTab }: Props) {
  const insets = useSafeAreaInsets();
  const lastScrollYRef = useRef(0);
  const chromeIdleTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [homeHeaderVisible, setHomeHeaderVisible] = useState(true);
  const setChromeVisibility = (visible: boolean) => {
    setHomeHeaderVisible(visible);
    onHeaderVisibilityChange?.(visible);
  };
  useEffect(() => {
    lastScrollYRef.current = 0;
    if (chromeIdleTimerRef.current) clearTimeout(chromeIdleTimerRef.current);
    setChromeVisibility(true);
    return () => {
      if (chromeIdleTimerRef.current) clearTimeout(chromeIdleTimerRef.current);
    };
  }, [mode, onHeaderVisibilityChange]);
  const handleWorkspaceScroll = (event: { nativeEvent: { contentOffset: { y: number } } }) => {
    const nextY = Math.max(0, event.nativeEvent.contentOffset.y);
    if (searchFocused || selected || commentsTarget) {
      if (chromeIdleTimerRef.current) clearTimeout(chromeIdleTimerRef.current);
      setChromeVisibility(true);
      lastScrollYRef.current = nextY;
      return;
    }
    if (Math.abs(nextY - lastScrollYRef.current) > 1) setChromeVisibility(false);
    if (chromeIdleTimerRef.current) clearTimeout(chromeIdleTimerRef.current);
    chromeIdleTimerRef.current = setTimeout(() => setChromeVisibility(true), 180);
    lastScrollYRef.current = nextY;
  };
  const [items, setItems] = useState<Instrument[]>([]);
  const [instrumentSearch, setInstrumentSearch] = useState("");
  const [searchFocused, setSearchFocused] = useState(false);
  const [stockRegistrySymbols, setStockRegistrySymbols] = useState<Set<string>>(() => new Set());
  const [selected, setSelected] = useState<Instrument | null>(null);
  const [openChartOnSelect, setOpenChartOnSelect] = useState(false);
  useEffect(() => { if (!selected) setOpenChartOnSelect(false); }, [selected]);
  useEffect(() => { onHeaderVisibilityChange?.(!selected); }, [selected, onHeaderVisibilityChange]);
  const [vector, setVector] = useState<QoinVectorDecision | null>(null);
  const [replayDecisionForMechanics, setReplayDecisionForMechanics] = useState<QoinVectorDecision | null>(null);
  const [replayMechanicsOpen, setReplayMechanicsOpen] = useState(false);
  const [catalogue, setCatalogue] = useState<QoinAlgorithmCatalogue | null>(null);
  const [catalogueStatus, setCatalogueStatus] = useState("loading");
  const [vectorLoading, setVectorLoading] = useState(false);
  const [vectorError, setVectorError] = useState("");
  const [registryError, setRegistryError] = useState("");
  const [liveBySymbol, setLiveBySymbol] = useState<Record<string, { state?: QoinMarketState; decision?: QoinVectorDecision; event?: QoinStreamUpdate["event"] }>>({});
  const [marketState, setMarketState] = useState<QoinMarketState | null>(null);
  const [streamStatus, setStreamStatus] = useState("disconnected");
  const [lastEvent, setLastEvent] = useState<QoinStreamUpdate["event"] | null>(null);
  const [news, setNews] = useState<QoinNewsItem[]>([]);
  const [newsStatus, setNewsStatus] = useState("loading");
  const [newsCategory] = useState("general");
  const [macroEvents, setMacroEvents] = useState<QoinMacroEvent[]>([]);
  const [calendarStatus, setCalendarStatus] = useState("loading");
  const [notifications, setNotifications] = useState<QoinNotification[]>([]);
  const [notificationPreferences, setNotificationPreferences] = useState<QoinNotificationPreferences | null>(null);
  const [notificationPreferencesStatus, setNotificationPreferencesStatus] = useState("loading");
  const [notificationsOpen, setNotificationsOpen] = useState(false);
  const [notificationActionBusy, setNotificationActionBusy] = useState(false);
  const [brokerListOpen, setBrokerListOpen] = useState(false);
  const [scannerSnapshot, setScannerSnapshot] = useState<QoinScannerSnapshot | null>(null);
  const [scannerSyncStatus, setScannerSyncStatus] = useState<"syncing" | "connected" | "offline" | "disconnected">("syncing");
  const [scannerLastSyncAtMs, setScannerLastSyncAtMs] = useState<number | null>(null);
  const [validatedOpportunities, setValidatedOpportunities] = useState<QoinValidatedOpportunity[]>([]);
  const [scannerBusy, setScannerBusy] = useState(false);
  const [scannerDetailsOpen, setScannerDetailsOpen] = useState(false);
  const [scannerInstrumentTelemetry, setScannerInstrumentTelemetry] = useState<Array<{symbol:string;venue:string;coverage?:QoinMarketDataCoverage;health?:QoinMarketProviderHealth;error?:string}>>([]);
  const [scannerTelemetryLoading, setScannerTelemetryLoading] = useState(false);
  const [accountOpen, setAccountOpen] = useState(false);
  const [profileOpen, setProfileOpen] = useState(false);
  const [qoinUser, setQoinUser] = useState<QoinUser | null>(null);
  const [autonomousJobId,setAutonomousJobId]=useState("");
  const [autonomousJob,setAutonomousJob]=useState<Record<string,unknown>|null>(null);
  const [autonomousChildren,setAutonomousChildren]=useState<QoinAutonomousBacktestChild[]>([]);
  const [autonomousBusy,setAutonomousBusy]=useState(false);
  const [autonomousError,setAutonomousError]=useState("");
  useEffect(()=>{let active=true;const restore=async()=>{try{const history=await listQoinAutonomousBacktests();if(!active)return;const latest=history.items?.[0];if(typeof latest?.job_id==="string")setAutonomousJobId(latest.job_id);}catch(error){if(active)setAutonomousError(error instanceof Error?error.message:"Autonomous backtest history unavailable.");}};if(qoinUser)void restore();else{setAutonomousJobId("");setAutonomousJob(null);setAutonomousChildren([]);}return()=>{active=false;};},[qoinUser?.uid]);
  useEffect(()=>{if(!qoinUser||!autonomousJobId)return;let active=true;const poll=async()=>{try{const result=await getQoinAutonomousBacktest(autonomousJobId);if(active){setAutonomousJob(result.job);setAutonomousChildren(result.children||[]);setAutonomousError("");}}catch(error){if(active)setAutonomousError(error instanceof Error?error.message:"Autonomous backtest status unavailable.");}};void poll();const timer=setInterval(()=>void poll(),2500);return()=>{active=false;clearInterval(timer);};},[qoinUser?.uid,autonomousJobId]);
  const handleAutonomousBacktest=async(forceStart=false)=>{if(autonomousBusy)return;const currentStatus=String(autonomousJob?.status||"");if(autonomousJobId&&!forceStart){const childSummary=autonomousChildren.slice(0,8).map(child=>child.provider+" · "+child.account_id+" · "+child.instrument+": "+child.status+(typeof child.duration_ms==="number"?" · "+Math.round(child.duration_ms/1000)+"s":"")+(child.error?" ("+child.error+")":child.result_ref?" · result "+child.result_ref:"")).join("\n");const discoverySummary=Array.isArray(autonomousJob?.discovery_errors)?autonomousJob.discovery_errors.slice(0,5).map(item=>typeof item==="string"?item:JSON.stringify(item)).join("\n"):"";const active=!autonomousJob||["discovering","queued","running","cancelling"].includes(currentStatus);const message=currentStatus+" · "+Number(autonomousJob?.completed||0)+"/"+Number(autonomousJob?.total||0)+" completed · "+Number(autonomousJob?.running||0)+" running · "+Number(autonomousJob?.queued||0)+" queued · "+Number(autonomousJob?.failed||0)+" failed · "+Number(autonomousJob?.cancelled||0)+" cancelled"+(childSummary?"\n\n"+childSummary:"")+(discoverySummary?"\n\ndiscovery: "+discoverySummary:"")+(autonomousError?"\n\n"+autonomousError:"");if(active){Alert.alert("autonomous backtest",message,[{text:"close",style:"cancel"},{text:"cancel",style:"destructive",onPress:()=>void cancelQoinAutonomousBacktest(autonomousJobId).catch(error=>setAutonomousError(error instanceof Error?error.message:"Cancellation failed."))}]);}else{Alert.alert("autonomous backtest",message,[{text:"close",style:"cancel"},{text:"new backtest",onPress:()=>void handleAutonomousBacktest(true)}]);}return;}setAutonomousBusy(true);setAutonomousError("");try{const now=Date.now();const result=await startQoinAutonomousBacktest({from_ms:now-365*24*60*60*1000,to_ms:now-10*60*1000,duration_minutes:60});setAutonomousJobId(result.job_id);Alert.alert("backtest","Autonomous market-wide instrument discovery started. Job: "+result.job_id);}catch(error){const message=error instanceof Error?error.message:"Could not start autonomous backtesting.";setAutonomousError(message);Alert.alert("backtest",message);}finally{setAutonomousBusy(false);}};

  const [commentsTarget, setCommentsTarget] = useState<Instrument | null>(null);
  const [algorithmBySymbol, setAlgorithmBySymbol] = useState<Record<string, 0 | 1>>({});
  const [selectedAlgorithmBySymbol, setSelectedAlgorithmBySymbol] = useState<Record<string,string>>({});
  const [algorithmDecisions, setAlgorithmDecisions] = useState<Record<string,QoinVectorDecision>>({});
  const [algorithmPickerSymbol, setAlgorithmPickerSymbol] = useState<string|null>(null);
  const selectedAlgorithmId = selected ? (selectedAlgorithmBySymbol[selected.engineSymbol] === "qoin-measure-ledger-v2" ? "qoin-vector-baseline" : selectedAlgorithmBySymbol[selected.engineSymbol] || "qoin-vector-baseline") : "qoin-vector-baseline";
  const selectedAlgorithm = catalogue?.algorithms.find((item)=>item.algorithm_id===selectedAlgorithmId);
  const [viewModeBySymbol, setViewModeBySymbol] = useState<Record<string, "live" | "backtest">>({});
  const [activeInstrumentMode, setActiveInstrumentMode] = useState<"live" | "backtest">("live");
  const [viewModesReady, setViewModesReady] = useState(false);

  const selectedMode = selected ? (selected.demo ? "live" : activeInstrumentMode) : "live";
  useEffect(() => {
    let active = true;
    void AsyncStorage.getItem("qoin:archive-card-modes").then((raw) => {
      if (!active) return;
      if (raw) {
        try {
          const parsed: unknown = JSON.parse(raw);
          if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
            const valid = Object.fromEntries(Object.entries(parsed).filter((entry) => entry[1] === "live" || entry[1] === "backtest")) as Record<string, "live" | "backtest">;
            setViewModeBySymbol(valid);
          }
        } catch { /* Ignore malformed local preference data and use live mode. */ }
      }
      setViewModesReady(true);
    }).catch(() => { if (active) setViewModesReady(true); });
    return () => { active = false; };
  }, []);
  useEffect(() => {
    if (viewModesReady) void AsyncStorage.setItem("qoin:archive-card-modes", JSON.stringify(viewModeBySymbol)).catch(() => undefined);
  }, [viewModeBySymbol, viewModesReady]);
  const cardTouchStart = useRef<Record<string, number>>({});
  const pendingAlgorithmActionRef = useRef<{ symbol: string; algorithmId: string } | null>(null);
  const pendingAccountPageRef = useRef<"profile" | "notifications" | null>(null);
  useEffect(() => {
    let active = true;
    try {
      const unsubscribe = subscribeQoinAuth((user) => {
        if (!active) return;
        setQoinUser(user);
        if (user && pendingAccountPageRef.current) {
          const pending = pendingAccountPageRef.current;
          pendingAccountPageRef.current = null;
          if (pending === "profile") setProfileOpen(true);
          else setNotificationsOpen(true);
        }
      });
      return () => { active = false; unsubscribe(); };
    } catch {
      return () => { active = false; };
    }
  }, []);
  useEffect(()=>{
    let active=true;
    if(!qoinUser){setSelectedAlgorithmBySymbol({});setAlgorithmDecisions({});return;}
    setSelectedAlgorithmBySymbol({});setAlgorithmDecisions({});
    getQoinAlgorithmSelections().then(({items})=>{
      if(active)setSelectedAlgorithmBySymbol(Object.fromEntries(items.map((item)=>[item.symbol,item.algorithm_id==="qoin-flow-momentum"||item.algorithm_id==="qoin-measure-ledger-v2"?"qoin-vector-baseline":item.algorithm_id])));
    }).catch((error:unknown)=>{if(active)Alert.alert("Algorithm selections unavailable",error instanceof Error?error.message:"Could not load saved algorithms.");});
    return()=>{active=false;};
  },[qoinUser?.uid]);
  useEffect(()=>{
    if(!qoinUser||!items.length){setAlgorithmDecisions({});return;}
    let active=true;
    const load=()=>{void Promise.all(items.map(async(item)=>{
      try{return [item.symbol,await getQoinAlgorithmDecision(item.engineSymbol)] as const;}catch{return null;}
    })).then((results)=>{if(active)setAlgorithmDecisions((current)=>({...current,...Object.fromEntries(results.filter((entry):entry is NonNullable<typeof entry>=>entry!==null))}));});};
    load();const timer=setInterval(load,10000);
    return()=>{active=false;clearInterval(timer);};
  },[qoinUser?.uid,items,selectedAlgorithmBySymbol]);
  const selectCardAlgorithm=async(item:Instrument,algorithmId:string)=>{
    if(!qoinUser){pendingAlgorithmActionRef.current={symbol:item.symbol,algorithmId};requireAuthentication("Sign in to save this research approach as your personal default.");return;}
    const manifest=catalogue?.algorithms.find((candidate)=>candidate.algorithm_id===algorithmId&&candidate.status==="active");
    if(!manifest)return;
    const previous=selectedAlgorithmBySymbol[item.engineSymbol]||"qoin-vector-baseline";
    setSelectedAlgorithmBySymbol((current)=>({...current,[item.engineSymbol]:algorithmId}));
    try{
      await saveQoinAlgorithmSelection({symbol:item.engineSymbol,algorithm_id:manifest.algorithm_id,version:manifest.version});
      const decision=await getQoinAlgorithmDecision(item.engineSymbol);
      setAlgorithmDecisions((current)=>({...current,[item.symbol]:decision}));
      if(selected?.symbol===item.symbol){setVector(decision);}
      setAlgorithmPickerSymbol(null);
    }catch(error){
      setSelectedAlgorithmBySymbol((current)=>({...current,[item.engineSymbol]:previous}));
      Alert.alert("Algorithm switch failed",error instanceof Error?error.message:"The backend did not save this algorithm selection.");
    }
  };
  useEffect(()=>{
    if(!qoinUser||!pendingAlgorithmActionRef.current||!catalogue?.algorithms.length)return;
    const pending=pendingAlgorithmActionRef.current;
    const item=items.find((candidate)=>candidate.symbol===pending.symbol);
    const ready=catalogue.algorithms.some((candidate)=>candidate.algorithm_id===pending.algorithmId&&candidate.status==="active");
    if(!item||!ready)return;
    pendingAlgorithmActionRef.current=null;
    void selectCardAlgorithm(item,pending.algorithmId);
  },[qoinUser?.uid,items,catalogue?.algorithms]);
  const previousActionRef = useRef<Record<string, string>>({});
  const notifiedEventIdsRef = useRef<Set<string>>(new Set());
  const markAllNotificationsRead = async () => {
    const unread = notifications.filter(item => !item.read);
    if (!unread.length || notificationActionBusy) return;
    const persisted = unread.every(item => /^[a-f0-9]{24}$/i.test(item.id));
    setNotificationActionBusy(true);
    try {
      await markQoinNotificationsRead(persisted ? unread.map(item => item.id) : undefined);
      setNotifications(current => current.map(item => ({ ...item, read: true })));
    } catch (reason) {
      Alert.alert("Notifications not updated", reason instanceof Error ? reason.message : "The backend did not confirm the read state.");
    } finally {
      setNotificationActionBusy(false);
    }
  };
  const unreadNotifications = notifications.filter((item) => !item.read).length;
  useEffect(() => {
    if (!scannerDetailsOpen || !qoinUser) return;
    let active = true;
    const targets = validatedOpportunities.slice(0, 8).map(item => ({ symbol: item.native_symbol, venue: item.venue_id }));
    if (!targets.length) { setScannerInstrumentTelemetry([]); setScannerTelemetryLoading(false); return; }
    setScannerTelemetryLoading(true);
    Promise.all(targets.map(async target => {
      const [coverage, health] = await Promise.allSettled([
        getQoinMarketDataCoverage(target.symbol, target.venue),
        getQoinMarketProviderHealth(target.symbol, target.venue),
      ]);
      return {
        ...target,
        coverage: coverage.status === "fulfilled" ? coverage.value : undefined,
        health: health.status === "fulfilled" ? health.value : undefined,
        error: coverage.status === "rejected" && health.status === "rejected" ? "Coverage and provider health endpoints are unavailable." : undefined,
      };
    })).then(rows => { if (active) setScannerInstrumentTelemetry(rows); })
      .finally(() => { if (active) setScannerTelemetryLoading(false); });
    return () => { active = false; };
  }, [scannerDetailsOpen, qoinUser?.uid, validatedOpportunities]);
  const activeLiveCount = scannerSnapshot?.active_opportunities ?? 0;
  const marketScanning = scannerSnapshot?.desired_state === "running" && scannerSnapshot?.status === "scanning";
  const scannerStale = scannerSnapshot?.status === "stale";
  const scannerStarting = scannerSnapshot?.desired_state === "running" && !marketScanning && !scannerStale;
  const scannerRecovering = scannerSnapshot?.desired_state === "running" && scannerStale;
  const scannerStopping = scannerSnapshot?.desired_state === "stopped" && (scannerSnapshot?.status === "stop_requested");
  const toggleMarketScanner = async () => {
    if (!qoinUser) { onAuthRequested(); return; }
    if (scannerBusy) return;
    setScannerBusy(true);
    try {
      if (scannerSnapshot?.desired_state === "running") {
        await stopQoinScanner();
      } else {
        await startQoinScanner();
      }
      // Always render the backend-confirmed worker state, never the command response.
      const next = await getQoinScannerState();
      setScannerSnapshot(next);
      setScannerSyncStatus("connected");
      setScannerLastSyncAtMs(Date.now());
    } catch (error) {
      setScannerSyncStatus("offline");
      Alert.alert("Scanner unavailable", error instanceof Error ? error.message : "Scanner control could not be saved.");
    } finally {
      setScannerBusy(false);
    }
  };
  const addNotification = (notification: QoinNotification) => {
    setNotifications((current) => current.some((item) => item.id === notification.id) ? current : [notification, ...current].slice(0, 100));
    void recordQoinNotification({ event_id: notification.id, symbol: notification.symbol, title: notification.title, body: notification.body, kind: notification.kind, details: notification.details })
      .then((stored) => setNotifications((current) => current.map((item) => item.id === notification.id ? { ...item, id: stored.id } : item)))
      .catch(() => { /* Keep the local live alert available during API outages. */ });
  };
  useEffect(() => {
    if (!qoinUser) {
      setScannerSnapshot(null);
      setScannerSyncStatus("disconnected");
      setScannerLastSyncAtMs(null);
      return;
    }
    let active = true;
    setScannerSyncStatus("syncing");
    const refresh = async () => {
      try {
        const snapshot = await getQoinScannerState();
        if (active) {
          setScannerSnapshot(snapshot);
          setScannerSyncStatus("connected");
          setScannerLastSyncAtMs(Date.now());
        }
      } catch {
        // Preserve the last confirmed state, but never present it as freshly synchronized.
        if (active) setScannerSyncStatus("offline");
      }
    };
    void refresh();
    const timer = setInterval(() => { void refresh(); }, 5_000);
    return () => { active = false; clearInterval(timer); };
  }, [qoinUser?.uid]);
  useEffect(() => {
    setValidatedOpportunities([]);
    if (!qoinUser) return;
    let active = true;
    const refresh = async () => {
      try {
        const result = await getQoinValidatedOpportunities();
        if (active) setValidatedOpportunities(result.items);
      } catch {
        // Fail closed: never retain another owner's or an expired cached Archive list.
        if (active) setValidatedOpportunities([]);
      }
    };
    void refresh();
    const timer = setInterval(() => { void refresh(); }, 15_000);
    return () => { active = false; clearInterval(timer); };
  }, [qoinUser?.uid]);
  useEffect(() => {
    if (!qoinUser) { setNotifications([]); return; }
    let active = true;
    void getQoinNotifications().then((result) => { if (active) setNotifications(result.notifications); })
      .catch(() => { /* Keep local stream notifications available if history is offline. */ });
    return () => { active = false; };
  }, [qoinUser?.uid]);
  useEffect(() => {
    if (!qoinUser) { setNotificationPreferences(null); setNotificationPreferencesStatus("Sign in to manage alert preferences."); return; }
    let active = true;
    setNotificationPreferencesStatus("Loading preferences…");
    void getQoinNotificationPreferences().then((preferences) => {
      if (!active) return;
      setNotificationPreferences(preferences);
      setNotificationPreferencesStatus("Preferences synced to your Qoin account.");
    }).catch(() => { if (active) setNotificationPreferencesStatus("Notification preferences are unavailable right now."); });
    return () => { active = false; };
  }, [qoinUser?.uid]);
  const changeNotificationPreference = async (key: keyof QoinNotificationPreferences, checked: boolean) => {
    if (!notificationPreferences) return;
    const previous = notificationPreferences;
    const next = { ...previous, [key]: checked };
    setNotificationPreferences(next);
    setNotificationPreferencesStatus("Saving preferences…");
    try {
      await updateQoinNotificationPreferences(next);
      setNotificationPreferencesStatus("Preferences saved to your Qoin account.");
    } catch (error) {
      setNotificationPreferences(previous);
      setNotificationPreferencesStatus(error instanceof Error ? error.message : "Could not save preferences.");
    }
  };
  const archived = useMemo(() => {
    if (!validatedOpportunities.length) return [];
    return validatedOpportunities.map((opportunity) => {
    const instrument = items.find((item) =>
      item.engineVenue === opportunity.venue_id
      && item.engineSymbol.toUpperCase() === opportunity.native_symbol.toUpperCase()
      && item.engineSymbol.length > 0
    );
    const opportunityDetail = `Validated ${opportunity.decision} · gross ${opportunity.gross_edge_bps.toFixed(2)} bps · spread ${opportunity.spread_cost_bps.toFixed(2)} · commission ${opportunity.commission_cost_bps.toFixed(2)} · slippage ${opportunity.slippage_cost_bps.toFixed(2)} · net ${opportunity.net_edge_bps.toFixed(2)} bps · entry timing ${opportunity.entry_timing_state || "pending"} · exit timing ${opportunity.exit_timing_state || "pending"} · Live timing ${opportunity.live_timing_eligible ? "eligible" : "pending"}.`;
    if (instrument) return {
      ...instrument,
      archived: true,
      detail: opportunityDetail,
      validatedDecision: opportunity.decision,
      validatedNetEdgeBps: opportunity.net_edge_bps,
      signalSnapshotId: opportunity.signal_snapshot_id,
      savedDecision: opportunity.saved_decision,
      validationEvidenceId: opportunity.validation_evidence_id,
      validationEvidenceObservedAtMs: opportunity.validation_evidence_observed_at_ms,
      validationEvidenceExpiresAtMs: opportunity.validation_evidence_expires_at_ms,
      portfolioRiskSnapshotId: opportunity.portfolio_risk_snapshot_id,
    };
    return {
      symbol: opportunity.native_symbol,
      engineSymbol: opportunity.native_symbol,
      name: opportunity.native_symbol,
      market: (opportunity.market_class || "Unknown") as Market,
      detail: opportunityDetail,
      venue: opportunity.venue_id,
      engineVenue: opportunity.venue_id,
      provider: opportunity.venue_id,
      providerStatus: "Validated scanner opportunity",
      archived: true,
      tint: "#F0B90B",
      validatedDecision: opportunity.decision,
      validatedNetEdgeBps: opportunity.net_edge_bps,
      signalSnapshotId: opportunity.signal_snapshot_id,
      savedDecision: opportunity.saved_decision,
      validationEvidenceId: opportunity.validation_evidence_id,
      validationEvidenceObservedAtMs: opportunity.validation_evidence_observed_at_ms,
      validationEvidenceExpiresAtMs: opportunity.validation_evidence_expires_at_ms,
      portfolioRiskSnapshotId: opportunity.portfolio_risk_snapshot_id,
    };
    });
  }, [items, validatedOpportunities]);
  const instruments = items;
  const discovered = useMemo(() => items.filter((item) => !item.archived && ["equity", "equities", "stocks"].includes(item.market.toLowerCase())), [items]);
  const stockInstruments = useMemo(() => items.filter((item) => !item.archived && (stockRegistrySymbols.has(item.engineSymbol.toUpperCase()) || /equity|equities|stock|etf/i.test(item.market))), [items, stockRegistrySymbols]);
  const forexInstruments = useMemo(() => items.filter((item) => !item.archived && /forex|foreign.?exchange|currency|\bfx\b/i.test(item.market + " " + item.symbol)), [items]);
  const derivativeInstruments = useMemo(() => items.filter((item) => !item.archived && /derivative|future|option|perpetual|swap|index|indices|commodity/i.test(item.market + " " + item.symbol)), [items]);
  const requireAuthentication = (_reason = "Sign in to access this private Qoin feature.") => {
    setAccountOpen(false);
    onAuthRequested();
  };
  const openCardComments = (item: Instrument) => setCommentsTarget(item);
  const openBacktestDecision = async (item: Instrument, runId: string, decisionId: string) => {
    try {
      const response = await getQoinBacktestDecision(runId, decisionId);
      const stored = response.decision;
      const trace = stored.vector_trace && typeof stored.vector_trace === "object" ? stored.vector_trace : {};
      const adaptive = stored.adaptive_mechanics && typeof stored.adaptive_mechanics === "object" ? stored.adaptive_mechanics : {};
      const vectorState = stored.vector_state && typeof stored.vector_state === "object" ? stored.vector_state : {};
      const snapshot = {
        ...vectorState, ...adaptive, ...trace,
        symbol: item.engineSymbol, venue: item.engineVenue,
        decision_id: stored.decision_event_id, decision: stored.action, action: stored.action,
        score: stored.score ?? undefined, reason: stored.reason ?? "Persisted historical decision",
        window_start_ms: stored.window_start_ms, window_end_ms: stored.window_end_ms,
        feature_trace: Array.isArray(trace.feature_trace) ? trace.feature_trace : Array.isArray(adaptive.feature_trace) ? adaptive.feature_trace : [],
        feature_names: Array.isArray(trace.feature_names) ? trace.feature_names : Array.isArray(adaptive.feature_names) ? adaptive.feature_names : [],
        vector_trace: { ...trace, adaptive_mechanics: stored.adaptive_mechanics ?? null, vector_state: stored.vector_state ?? null, interaction_state: stored.interaction_state ?? null, learned_live_contribution: stored.learned_live_contribution ?? null },
        market_mechanics: stored.market_mechanics ?? null,
      } as unknown as QoinVectorDecision;
      setReplayDecisionForMechanics(snapshot);
      setReplayMechanicsOpen(true);
    } catch (reason) {
      Alert.alert("Historical Mechanics unavailable", reason instanceof Error ? reason.message : "The persisted decision trace could not be loaded.");
    }
  };
  const openInstrument = (item: Instrument) => {
    setActiveInstrumentMode("live");
    setOpenChartOnSelect(false);
    setSelected(item);
  };
  const switchInstrumentMode = (item: Instrument, nextMode: "live" | "backtest") => {
    setViewModeBySymbol((current) => ({ ...current, [item.symbol]: nextMode }));
    setActiveInstrumentMode(nextMode);
    setOpenChartOnSelect(false);
    setSelected(item);
  };
  useEffect(() => { let active = true; getQoinAlgorithmCatalogue().then((data) => { if (active) { setCatalogue(data); setCatalogueStatus("loaded"); } }).catch(() => { if (active) setCatalogueStatus("unavailable"); }); return () => { active = false; }; }, []);
  useEffect(() => {
    let active = true;
    getQoinInstruments().then(({ items }) => {
      if (!active) return;
      const colors = ["#F0B90B", "#F0B90B", "#F8D12F", "#B7BDC6", "#F6465D", "#848E9C"];
      const canonicalItems = items.filter((item): item is typeof item & { venue_id: string } =>
        typeof item.venue_id === "string" && item.venue_id.trim().length > 0);
      const missingVenueCount = items.length - canonicalItems.length;
      setRegistryError(missingVenueCount ? `${missingVenueCount} registry entries were excluded because they lack a canonical venue ID.` : "");
      setItems(canonicalItems.map((item, index) => ({
        symbol: item.symbol, engineSymbol: item.engine_symbol, name: item.name,
        market: item.asset_class, detail: item.description, venue: item.venue, engineVenue: item.venue_id, provider: item.provider, providerStatus: item.provider_status, quoteCurrency: item.quote_currency || undefined,
        archived: false, tint: colors[index % colors.length],
      })));
    }).catch((error: unknown) => { if (active) setRegistryError("Market data is temporarily unavailable. Please try again shortly."); });
    return () => { active = false; };
  }, []);
  useEffect(() => {
    let active = true;
    getQoinStocksInstruments()
      .then(({ items }) => {
        if (active) setStockRegistrySymbols(new Set(items.map((item) => item.engine_symbol.toUpperCase())));
      })
      .catch(() => {
        if (active) setStockRegistrySymbols(new Set());
      });
    return () => { active = false; };
  }, []);
  useEffect(() => {
    let active = true;
    const load = () => {
      setNewsStatus("loading");
      getQoinNews(newsCategory).then((result) => {
        if (!active) return;
        setNews(result.items);
        setNewsStatus(result.status === "ok" ? "connected" : result.message || result.status);
      }).catch((error: unknown) => {
        if (active) setNewsStatus(error instanceof Error ? error.message : "News provider unavailable");
      });
    };
    load();
    const timer = setInterval(load, 5 * 60 * 1000);
    return () => { active = false; clearInterval(timer); };
  }, [newsCategory]);
  useEffect(() => {
    let active = true;
    const load = () => getQoinCalendar().then((result) => {
      if (!active) return;
      setMacroEvents(result.items);
      setCalendarStatus(result.status === "ok" ? "connected" : result.message || result.status);
    }).catch((error: unknown) => { if (active) setCalendarStatus(error instanceof Error ? error.message : "Calendar provider unavailable"); });
    load();
    const timer = setInterval(load, 15 * 60 * 1000);
    return () => { active = false; clearInterval(timer); };
  }, []);
  const data = mode === "Archive" ? archived : mode === "Forex" ? forexInstruments : mode === "Stocks" ? stockInstruments : derivativeInstruments;
  const normalizedSearch = instrumentSearch.trim().toLowerCase();
  const filteredData = useMemo(() => normalizedSearch ? data.filter((item) => [item.name, item.symbol, item.market, item.detail, item.venue, item.engineVenue, item.provider, item.providerStatus].filter(Boolean).join(" ").toLowerCase().includes(normalizedSearch)) : data, [data, normalizedSearch]);
  void news;
  void newsStatus;
  void newsCategory;
  void macroEvents;
  void calendarStatus;
  void MobileOperatingCyclePanel;
  useEffect(() => {
    
  },[selected?.engineSymbol,selectedAlgorithmId]);

  useEffect(() => {
    if (!selected || selected.demo) {
      setVector(null);
      setVectorError("");
      setVectorLoading(false);
      return;
    }
    if (selected.savedDecision) {
      setVector(selected.savedDecision);
      setVectorError("");
      setVectorLoading(false);
      return;
    }
    let current = true;
    setVector(null);
    setVectorError("");
    setVectorLoading(true);
    (qoinUser ? getQoinAlgorithmDecision(selected.engineSymbol, selected.engineVenue) : getInstrumentVector(selected.engineSymbol, selected.engineVenue)).then((result) => {
      if (!current) return;
      if (result.action || result.decision_vector) {
        setVector(result);
        setLiveBySymbol((current) => ({ ...current, [selected.engineSymbol.toUpperCase()]: { ...current[selected.engineSymbol.toUpperCase()], decision: result } }));
      } else {
        setVectorError(result.reason || "No persisted engine vector exists for this instrument yet.");
      }
    }).catch((error: unknown) => {
      if (current) setVectorError("Research data is temporarily unavailable. Please try again.");
    }).finally(() => {
      if (current) setVectorLoading(false);
    });
    return () => { current = false; };
  }, [selected?.engineSymbol, selected?.signalSnapshotId, selectedAlgorithmId, qoinUser?.uid]);
  useEffect(() => {
    if (!selected || selected.demo) { setMarketState(null); setLastEvent(null); return; }
    let active = true;
    getQoinMarketState(selected.engineSymbol, selected.engineVenue).then(state=>{if(active)setMarketState(state);}).catch(()=>undefined);
    return()=>{active=false;};
  },[selected?.engineSymbol,selectedAlgorithmId]);

  useEffect(() => {
    const symbols=Array.from(new Set(items.map(item=>item.engineSymbol)));
    if(!symbols.length)return;
    let active=true;
    const unsubscribe=subscribeQoinStream(symbols,(update)=>{
      if(!active)return;
      if(update.type==="archive.opportunity.updated"){
        if(qoinUser){
          void getQoinValidatedOpportunities().then(result=>{
            if(active)setValidatedOpportunities(result.items);
          }).catch(()=>undefined);
        }
        return;
      }
      if(update.type==="market.update"&&update.symbol){
        const symbol=update.symbol.toUpperCase();
        if(update.decision?.action){
          const action=update.decision.action.toUpperCase(),previous=previousActionRef.current[symbol];
          if((action==="BUY"||action==="SELL")&&previous!==action){
            addNotification({id:"decision-"+symbol+"-"+action+"-"+(update.server_ts_ms||Date.now()),symbol,title:symbol+" state-paced decision: "+action,body:(update.decision.reason||"The state-paced decision changed.")+" Magnitude "+(update.decision.magnitude??0).toFixed(3)+". No broker order was submitted; execution remains separately gated.",kind:"signal",createdAt:update.server_ts_ms||Date.now(),read:false,details:JSON.stringify(update.decision,null,2)});
          }
          previousActionRef.current[symbol]=action;
        }
        if(update.event&&(update.event.event_type==="liquidation"||update.event.liquidation_side)){
          const eventId=update.event.event_id||symbol+"-"+(update.event.ts_ms||update.server_ts_ms||Date.now());
          if(!notifiedEventIdsRef.current.has(eventId)){
            notifiedEventIdsRef.current.add(eventId);
            addNotification({id:"liquidation-"+eventId,symbol,title:symbol+" liquidation event",body:"Liquidation side: "+(update.event.liquidation_side||update.event.side||"not supplied")+". Price: "+(update.event.price??"not supplied")+".",kind:"liquidation",createdAt:update.event.ts_ms||update.server_ts_ms||Date.now(),read:false,details:JSON.stringify(update.event,null,2)});
          }
        }
        setLiveBySymbol(current=>({...current,[symbol]:{state:update.state,decision:update.decision,event:update.event}}));
        if(selected?.engineSymbol.toUpperCase()===symbol){
          if(update.state)setMarketState(update.state);
          if(update.event){
            setLastEvent(update.event);
          }
          if(update.decision&&selectedAlgorithmId==="qoin-vector-baseline"&&!selected.signalSnapshotId){
            setVector(update.decision);
          }
        }
      }
      if(update.type==="stream.gap"){
        setStreamStatus("gap — resynchronizing state-paced snapshots");
        if(selected){
          void Promise.all([
            qoinUser?getQoinAlgorithmDecision(selected.engineSymbol,selected.engineVenue):getInstrumentVector(selected.engineSymbol,selected.engineVenue),
            getQoinMarketState(selected.engineSymbol,selected.engineVenue),
          ]).then(([decision,state])=>{
            if(!active)return;
            if(!selected.signalSnapshotId&&(decision.action||decision.decision_vector))setVector(decision);
            setMarketState(state);
          }).catch(()=>{if(active)setVectorError("State-paced snapshot resynchronization failed.");});
        }
      }
    },setStreamStatus);
    return()=>{active=false;unsubscribe();};
  },[items,selected?.engineSymbol,selectedAlgorithmId,qoinUser?.uid]);

  useEffect(() => {
    const current = selected ? liveBySymbol[selected.engineSymbol.toUpperCase()] : undefined;
    setMarketState(current?.state || null);
    setLastEvent(current?.event || null);
  }, [selected?.engineSymbol, liveBySymbol]);


  return (
    <SafeAreaView style={styles.screen} edges={["top"]}>
      <View pointerEvents={homeHeaderVisible ? "auto" : "none"} style={[styles.homeHeader, { display: selected ? "none" : "flex", top: insets.top, opacity: homeHeaderVisible ? 1 : 0, transform: [{ translateY: homeHeaderVisible ? 0 : -104 }] }]}>
        <View style={styles.topline}>
          <Text style={styles.brand}>Qoin</Text>
          <View style={styles.topActions}>
            <Pressable accessibilityRole="button" accessibilityLabel={`Notifications ${unreadNotifications} unread`} onPress={() => setNotificationsOpen(true)} style={styles.notificationButton}>
              <Text style={styles.notificationGlyph}>🔔</Text>
              {unreadNotifications>0?<View style={styles.notificationBadge}><Text style={styles.notificationBadgeText}>{unreadNotifications>99?"99+":unreadNotifications}</Text></View>:null}
            </Pressable>
            <Pressable accessibilityRole="button" accessibilityLabel="Open account menu" onPress={() => setAccountOpen(true)} style={styles.avatar}>
              <Image source={{ uri: qoinUser?.photoURL || QOIN_DEFAULT_AVATAR_URL }} style={styles.avatarImage} resizeMode="cover" />
            </Pressable>
          </View>
        </View>
        <View style={styles.mobileQuickActions}>
          <Pressable accessibilityRole="button" onPress={() => setBrokerListOpen(true)} style={styles.mobileQuickAction}><Text style={styles.mobileQuickActionText}>Brokers</Text></Pressable>
          <Pressable accessibilityRole="button" onPress={() => void handleAutonomousBacktest()} style={styles.mobileQuickAction}><Text style={styles.mobileQuickActionText}>{autonomousBusy?"starting…":autonomousJob?"backtest · "+String(autonomousJob.status):"backtest"}</Text></Pressable>
          <Pressable accessibilityRole="button" onPress={() => { const item=selected || filteredData[0]; if(item){setSelected(item);setViewModeBySymbol(current=>({...current,[item.symbol]:"live"}));} else Alert.alert("Live","Choose an instrument from the market list first."); }} style={styles.mobileQuickAction}><Text style={styles.mobileQuickActionText}>Live</Text></Pressable>
          <Pressable accessibilityRole="button" accessibilityState={{disabled:scannerBusy||scannerStopping}} disabled={scannerBusy||scannerStopping} onLongPress={() => setScannerDetailsOpen(true)} delayLongPress={500} onPress={() => void toggleMarketScanner()} style={[styles.mobileQuickAction,(marketScanning||scannerStarting||scannerRecovering)&&styles.mobileQuickActionActive]}>
            <Text style={[styles.mobileQuickActionText,(marketScanning||scannerStarting||scannerRecovering)&&styles.mobileQuickActionTextActive]}>{scannerSyncStatus==="offline"?"Scanner offline":scannerRecovering?"Recovering":scannerStarting?"Starting":scannerStopping?"Stopping":marketScanning?"Scanner on":"Scanner"}</Text>
          </Pressable>
        </View>
      </View>
      <ScrollView style={{ flex: 1, minHeight: 0, display: selected ? "none" : "flex" }} contentContainerStyle={styles.content} keyboardShouldPersistTaps="handled" onScroll={handleWorkspaceScroll} scrollEventThrottle={16}>
        {mode !== "Archive" && registryError ? <Text accessibilityRole="alert" style={styles.disclaimer}>Instrument registry unavailable: {registryError}. No sample instruments are being substituted.</Text> : null}
         {filteredData.length ? <View style={styles.instrumentList}>
          {filteredData.map((item) => {
            const snapshot = liveBySymbol[item.engineSymbol.toUpperCase()];
            const decision = algorithmDecisions[item.symbol] || snapshot?.decision;
            const archiveAction = mode === "Archive" ? item.validatedDecision : undefined;
            const archiveEdge = item.validatedNetEdgeBps;
            const eventAgeMs = snapshot?.event?.ts_ms != null ? Date.now() - snapshot.event.ts_ms : null;
            const marketStatus = item.demo ? "Sample"
              : eventAgeMs != null ? (eventAgeMs >= 0 && eventAgeMs <= 15_000 ? "Live" : "Stale")
              : snapshot?.state ? "Market data" : (decision || archiveAction) ? "Signal" : "Waiting";
            const displayedValue = mode === "Archive" ? (item.demo ? "—" : archiveEdge == null ? "—" : archiveEdge.toFixed(2) + " bps") : ((snapshot?.state?.last_price ?? snapshot?.state?.mark_price)?.toLocaleString(undefined,{maximumFractionDigits:8}) ?? (item.demoPrice?.toLocaleString(undefined,{maximumFractionDigits:8}) ?? "—"));
            const priceMetricLabel = snapshot?.state?.last_price != null ? "Last price" : snapshot?.state?.mark_price != null ? "Mark price" : "Last price";
            const formatCardAction = (value?: string) => value ? value.slice(0, 1).toUpperCase() + value.slice(1).toLowerCase() : "No signal";
            const displayedAction = mode === "Archive" ? (item.demo ? "Sample only" : archiveAction ? formatCardAction(archiveAction) : "Not validated") : formatCardAction(decision?.action);
            return <View key={item.engineVenue + ":" + item.symbol} style={styles.marketChatCard}>
              <Pressable android_ripple={{ color: "transparent" }} accessibilityRole="button" accessibilityLabel={"Open " + item.name + " mechanics"} onPress={() => openInstrument(item)} style={styles.marketCardContent}>
                <View style={styles.marketCardMeta}>
                  <View style={styles.marketCardIdentity}>
                    <View style={styles.marketCardAvatar}><Text style={styles.marketCardAvatarText}>{item.symbol.slice(0,1)}</Text></View>
                    <View style={styles.marketCardName}>
                      <Text numberOfLines={1} style={styles.marketCardNameText}>{item.name}</Text>
                      <Text style={styles.marketCardSymbol}>{item.symbol}</Text>
                    </View>
                  </View>
                  <Text style={[styles.marketCardStatus, !item.demo && marketStatus === "Live" && styles.marketCardStatusActive]}>{marketStatus}</Text>
                </View>

                <View style={styles.marketCardSecondary}>
                  <Text numberOfLines={1} style={styles.marketCardSecondaryText}>{item.market}</Text>
                  <Text numberOfLines={1} style={styles.marketCardSecondaryText}>· {item.provider || "Provider unavailable"}</Text>
                  <Text numberOfLines={1} style={styles.marketCardSecondaryText}>· {item.venue || "Venue unavailable"}</Text>
                </View>

                <View style={styles.marketCardPreview}>
                  <Text style={styles.marketCardPreviewMark}>●</Text>
                  <View style={styles.marketCardPreviewCopy}>
                    <Text style={styles.marketCardPreviewLabel}>Market brief</Text>
                    <Text numberOfLines={3} style={styles.marketCardPreviewText}>{item.demo ? "Sample instrument; no live market feed is connected." : item.detail || item.name + " is listed in the " + item.market + " market."}</Text>
                  </View>
                </View>

                <View style={styles.marketCardResult}>
                  <View style={styles.marketCardMetric}>
                    <Text style={styles.marketCardMetricLabel}>{mode === "Archive" ? "Validated net edge" : priceMetricLabel}</Text>
                    <Text numberOfLines={1} style={styles.marketCardMetricValue}>{displayedValue}</Text>
                  </View>
                  <View style={styles.marketCardMetric}>
                    <Text style={styles.marketCardMetricLabel}>{mode === "Archive" ? "Validated action" : "Engine assessment"}</Text>
                    <Text numberOfLines={1} style={styles.marketCardMetricAction}>{displayedAction}</Text>
                  </View>
                  <View style={styles.marketCardMetric}>
                    <Text style={styles.marketCardMetricLabel}>Spread</Text>
                    <Text numberOfLines={1} style={styles.marketCardMetricValue}>{snapshot?.state?.spread_bps == null ? "—" : snapshot.state.spread_bps.toFixed(2) + " bps"}</Text>
                    {snapshot?.state?.best_bid != null || snapshot?.state?.best_ask != null ? <Text numberOfLines={1} style={styles.marketCardMetricLabel}>Bid {snapshot?.state?.best_bid == null ? "—" : snapshot.state.best_bid.toLocaleString(undefined,{maximumFractionDigits:8})} · Ask {snapshot?.state?.best_ask == null ? "—" : snapshot.state.best_ask.toLocaleString(undefined,{maximumFractionDigits:8})}</Text> : null}
                    {snapshot?.state?.funding_rate != null ? <Text numberOfLines={1} style={styles.marketCardMetricLabel}>Funding {snapshot.state.funding_rate.toFixed(5)}</Text> : null}
                    {snapshot?.state?.open_interest != null ? <Text numberOfLines={1} style={styles.marketCardMetricLabel}>Open interest {snapshot.state.open_interest.toLocaleString(undefined,{maximumFractionDigits:2})}</Text> : null}
                    {snapshot?.state?.basis_bps != null ? <Text numberOfLines={1} style={styles.marketCardMetricLabel}>Basis {snapshot.state.basis_bps.toFixed(2)} bps</Text> : null}
                  </View>
                </View>

                <View style={styles.marketCardActivity}>
                  <Text style={styles.marketCardActivityText}>Engine variables · {decision?.feature_trace?.length ?? "—"}</Text>
                  <Text style={styles.marketCardActivityText}>Discussion unavailable · no backend API</Text>
                </View>


              </Pressable>

              <View style={styles.marketCardFooter}>
                <View style={styles.marketCardFooterTop}>
                  <Pressable accessibilityRole="button" onPress={() => openCardComments(item)} style={styles.marketCardCommentPrompt}>
                    <Text numberOfLines={1} style={styles.marketCardCommentPromptText}>Discussion unavailable</Text>
                  </Pressable>
                  <Text numberOfLines={1} style={styles.marketCardFooterSymbol}>{item.symbol} · {item.market}</Text>
                </View>
                <View style={styles.marketCardActions}>
                  <Pressable accessibilityRole="button" accessibilityLabel={"Open live mechanics for " + item.symbol} onPress={() => switchInstrumentMode(item, "live")} style={styles.marketCardAction}><Text style={styles.marketCardActionIcon}>↗</Text><Text style={styles.marketCardActionLabel}>Live</Text></Pressable>
                  <Pressable accessibilityRole="button" accessibilityLabel={"Backtest " + item.symbol} onPress={() => switchInstrumentMode(item, "backtest")} style={styles.marketCardAction}><Text style={styles.marketCardActionIcon}>◷</Text><Text style={styles.marketCardActionLabel}>Backtest</Text></Pressable>
                  <Pressable accessibilityRole="button" accessibilityLabel={"Open chart for " + item.symbol} onPress={() => { setOpenChartOnSelect(true); openInstrument(item); }} style={styles.marketCardAction}><Text style={styles.marketCardActionIcon}>▥</Text><Text style={styles.marketCardActionLabel}>Chart</Text></Pressable>
                  <Pressable accessibilityRole="button" accessibilityState={{ disabled: true }} disabled style={styles.marketCardAction}><Text style={styles.marketCardActionIcon}>♡</Text><Text style={styles.marketCardActionLabel}>Unavailable</Text></Pressable>
                  <Pressable accessibilityRole="button" accessibilityLabel={"Discussion unavailable for " + item.symbol} onPress={() => openCardComments(item)} style={styles.marketCardAction}><Text style={styles.marketCardActionIcon}>☰</Text><Text style={styles.marketCardActionLabel}>Info</Text></Pressable>
                </View>
              </View>
            </View>;
          })}
        </View> : <View style={styles.empty}><Text style={styles.emptyTitle}>{normalizedSearch ? "No instruments match your search." : mode === "Archive" ? "No validated opportunities are available yet." : mode === "Forex" ? "No forex instruments are currently listed." : mode === "Stocks" ? "No stocks instruments are currently listed." : "No derivatives instruments are currently listed."}</Text></View>}


      </ScrollView>

      <Modal visible={scannerDetailsOpen} transparent animationType="fade" onRequestClose={() => setScannerDetailsOpen(false)}>
        <Pressable style={styles.brokerModalShade} onPress={() => setScannerDetailsOpen(false)}>
          <Pressable style={styles.brokerModalCard} onPress={(event) => event.stopPropagation()}>
            <View style={styles.brokerModalHeader}>
              <View style={{ flex: 1, gap: 3 }}>
                <Text style={styles.kicker}>SCANNER TELEMETRY</Text>
                <Text style={styles.brokerModalTitle}>Scanner status</Text>
                <Text style={styles.attentionCaption}>Connection: {scannerSyncStatus} · Last sync: {scannerLastSyncAtMs ? new Date(scannerLastSyncAtMs).toLocaleTimeString() : "not yet synchronized"}</Text>
              </View>
              <Pressable accessibilityRole="button" accessibilityLabel="Close scanner details" onPress={() => setScannerDetailsOpen(false)} style={styles.close}><Text style={styles.closeText}>×</Text></Pressable>
            </View>
            <ScrollView style={styles.brokerModalScroll} contentContainerStyle={{ paddingBottom: 18 }}>
              {scannerSnapshot ? <View style={styles.backtestMetrics}>
                {([
                  ["Service", scannerSnapshot.status],
                  ["Desired state", scannerSnapshot.desired_state],
                  ["Active opportunities", String(scannerSnapshot.active_opportunities)],
                  ["Observed instruments", String(scannerSnapshot.instruments_observed ?? "—")],
                  ["Fresh market checks", String(scannerSnapshot.fresh_market_checks ?? "—")],
                  ["Discovered accounts", String(scannerSnapshot.broker_accounts_discovered ?? "—")],
                  ["Pending validation", String(scannerSnapshot.pending_validation_checks ?? "—")],
                  ["Worker", scannerSnapshot.scanner_worker ?? "—"],
                  ["Lease", scannerSnapshot.lease_expired ? "Expired" : scannerSnapshot.lease_owner ?? "Not reported"],
                  ["Heartbeat", scannerSnapshot.heartbeat_at_ms ? new Date(scannerSnapshot.heartbeat_at_ms).toLocaleTimeString() : "—"],
                ] as Array<[string,string]>).map(([label,value]) => <View key={label} style={styles.backtestMetric}><Text style={styles.engineLabel}>{label}</Text><Text style={styles.engineValue}>{value}</Text></View>)}
              </View> : <Text style={styles.noteCopy}>Scanner telemetry has not been returned by the backend.</Text>}
              <MarketCoveragePanel />
              <Text style={styles.engineLabel}>Validated instrument coverage & provider health</Text>
              {scannerTelemetryLoading ? <Text style={styles.noteCopy}>Loading coverage and freshness diagnostics…</Text> : scannerInstrumentTelemetry.length ? scannerInstrumentTelemetry.map(item => <View key={item.venue+":"+item.symbol} style={styles.backtestFill}>
                <Text style={styles.engineValue}>{item.symbol} · {item.venue}</Text>
                <Text style={styles.newsMeta}>Coverage: {item.coverage?.status ?? "unavailable"} · historical {item.coverage?.historical_event_count ?? "—"} · live {item.coverage?.live_event_count ?? "—"}</Text>
                <Text style={styles.newsMeta}>Provider: {item.health?.provider_configuration_status ?? "unavailable"} · freshness {item.health?.freshness_status ?? "unavailable"} · worker {item.health?.worker_lease_status ?? "—"}</Text>
                <Text style={styles.noteCopy}>{item.health?.coverage_note ?? item.error ?? "No provider health note was returned."}</Text>
              </View>) : <Text style={styles.noteCopy}>No validated scanner opportunities are currently available for coverage diagnostics.</Text>}
              <Text selectable style={styles.traceJson}>{scannerSnapshot ? JSON.stringify(scannerSnapshot, null, 2) : ""}</Text>
              <Text style={styles.noteCopy}>Scanner controls only start or stop the scanner service. They do not submit or manage orders.</Text>
            </ScrollView>
          </Pressable>
        </Pressable>
      </Modal>
      <Modal visible={brokerListOpen} transparent animationType="fade" onRequestClose={() => setBrokerListOpen(false)}>
        <Pressable style={styles.brokerModalShade} onPress={() => setBrokerListOpen(false)}>
          <Pressable style={styles.brokerModalCard} onPress={(event) => event.stopPropagation()}>
            <View style={styles.brokerModalHeader}>
              <View style={{flex:1,gap:3}}>
                <Text style={styles.kicker}>QOIN CONNECTIONS</Text>
                <Text style={styles.brokerModalTitle}>Broker list</Text>
                <Text style={styles.attentionCaption}>Choose providers and review live account readiness.</Text>
              </View>
              <Pressable accessibilityRole="button" accessibilityLabel="Close broker list" onPress={() => setBrokerListOpen(false)} style={styles.close}><Text style={styles.closeText}>×</Text></Pressable>
            </View>
            <ScrollView style={styles.brokerModalScroll} contentContainerStyle={{paddingBottom:18}} keyboardShouldPersistTaps="handled">
              <MobileBrokerCollectionPanel />
              <Pressable accessibilityRole="button" onPress={() => { setBrokerListOpen(false); onSettingsRequested?.(); }} style={{ paddingVertical: 12 }}><Text style={styles.backtestRunText}>Manage linked accounts, discovery & credentials</Text></Pressable>
            </ScrollView>
          </Pressable>
        </Pressable>
      </Modal>
      <Modal visible={Boolean(commentsTarget)} transparent animationType="slide" onRequestClose={() => setCommentsTarget(null)}>
        <View style={{ flex: 1, justifyContent: "flex-end", backgroundColor: "rgba(0,0,0,0.68)" }}>
          <Pressable style={{ position: "absolute", top: 0, right: 0, bottom: 0, left: 0 }} onPress={() => setCommentsTarget(null)} />
          <View style={{ flex: 1, width: "100%", height: "100%", maxHeight: "100%", backgroundColor: "#0B0E11", borderTopLeftRadius: 20, borderTopRightRadius: 20, overflow: "hidden", paddingTop: 13, paddingHorizontal: 16, paddingBottom: 18 }}>
            <View style={{ width: 34, height: 4, borderRadius: 3, alignSelf: "center", backgroundColor: "#2B3139", marginBottom: 14 }} />
            <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 10, paddingBottom: 12 }}>
              <View style={{ flex: 1, minWidth: 0, gap: 3 }}>
                <Text style={{ color: "#F0B90B", fontSize: 8, fontWeight: "800", letterSpacing: 1 }}>MARKET DISCUSSION</Text>
                <Text numberOfLines={1} style={{ color: "#EAECEF", fontSize: 15, fontWeight: "800" }}>{commentsTarget?.symbol} · {commentsTarget?.name}</Text>
              </View>
              <Pressable accessibilityRole="button" accessibilityLabel="Close discussion" onPress={() => setCommentsTarget(null)} style={{ width: 30, height: 30, alignItems: "center", justifyContent: "center" }}><Text style={{ color: "#848E9C", fontSize: 22 }}>×</Text></Pressable>
            </View>
            <View style={{ flex: 1, justifyContent: "center", alignItems: "center", padding: 22 }}>
              <Text style={{ color: "#EAECEF", fontSize: 12, fontWeight: "700", textAlign: "center" }}>Discussion is unavailable</Text>
              <Text style={{ color: "#848E9C", fontSize: 10, lineHeight: 16, textAlign: "center", marginTop: 8 }}>The current backend contract exposes no like, comment, thread or reply endpoints. No local counts or comments are fabricated.</Text>
            </View>
          </View>
        </View>
      </Modal>
      <Modal visible={accountOpen} transparent animationType="fade" onRequestClose={() => setAccountOpen(false)}>
        <Pressable style={styles.accountShade} onPress={() => setAccountOpen(false)}><Pressable style={styles.accountSheet} onPress={(event) => event.stopPropagation()}>
          <View style={styles.accountIdentity}><View style={styles.accountAvatar}><Image source={{ uri: qoinUser?.photoURL || QOIN_DEFAULT_AVATAR_URL }} style={styles.accountAvatarImage} resizeMode="cover" /></View><View style={{ flex: 1 }}><Text style={styles.accountName}>{qoinUser?.displayName || (qoinUser ? "Qoin member" : "Guest")}</Text><Text style={styles.accountEmail}>{qoinUser?.email || (qoinUser ? "Signed in" : "Browse Qoin without an account")}</Text></View></View>
          {qoinUser ? <>
            <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); setProfileOpen(true); }}><Text style={styles.accountActionText}>Profile</Text></Pressable>
            {onPositionsRequested ? <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); onPositionsRequested(); }}><Text style={styles.accountActionText}>Positions</Text></Pressable> : null}
            {onWalletRequested ? <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); onWalletRequested(); }}><Text style={styles.accountActionText}>Wallet · M-Pesa</Text></Pressable> : null}
            {onSettingsRequested ? <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); onSettingsRequested(); }}><Text style={styles.accountActionText}>Broker & trading settings</Text></Pressable> : null}
            <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); setNotificationsOpen(true); }}><Text style={styles.accountActionText}>Notifications {unreadNotifications ? "· " + unreadNotifications + " unread" : ""}</Text></Pressable>
            <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); void signOutQoinUser().catch((error) => Alert.alert("Sign out failed", error instanceof Error ? error.message : "Try again.")); }}><Text style={styles.accountActionText}>Sign out</Text></Pressable>
          </> : <>
            <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); pendingAccountPageRef.current = "profile"; requireAuthentication("Sign in to view and manage your Qoin profile."); }}><Text style={styles.accountActionText}>Profile</Text></Pressable>
            {onWalletRequested ? <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); onWalletRequested(); }}><Text style={styles.accountActionText}>Wallet · M-Pesa</Text></Pressable> : null}
            <Text style={styles.accountActionText}>Public research is available without signing in.</Text>
          </>}
        </Pressable></Pressable>
      </Modal>
      <Modal visible={profileOpen} transparent animationType="slide" onRequestClose={() => setProfileOpen(false)}>
        <View style={styles.sheetShade}><ScrollView style={styles.profileModal} contentContainerStyle={{ paddingBottom: Math.max(20, insets.bottom + 12) }} keyboardShouldPersistTaps="handled">
          <View style={styles.modalHeader}><View><Text style={styles.kicker}>YOUR ACCOUNT</Text><Text style={styles.modalTitle}>Profile</Text></View><Pressable onPress={() => setProfileOpen(false)} style={styles.close}><Text style={styles.closeText}>×</Text></Pressable></View>
          <View style={styles.profileIdentity}><View style={styles.profileAvatar}><Image source={{ uri: qoinUser?.photoURL || QOIN_DEFAULT_AVATAR_URL }} style={{ width: 44, height: 44, borderRadius: 22 }} resizeMode="cover" /></View><View style={{ flex: 1 }}><Text style={styles.accountName}>{qoinUser?.displayName || "Qoin member"}</Text><Text style={styles.accountEmail}>{qoinUser?.email || ""}</Text></View></View>
          <Text style={styles.profileUidLabel}>QOIN ACCOUNT ID</Text><Text selectable style={styles.profileUid}>{qoinUser?.uid || ""}</Text>
          <View style={{padding:12,borderRadius:0,borderWidth:0,borderColor:"transparent",backgroundColor:"transparent",gap:8}}>
            <Text style={{color: "#F0B90B",fontSize:9,fontWeight:"800",letterSpacing:1}}>ACCOUNT PREFERENCES</Text>
            <Text style={{color: "#EAECEF",fontSize:12,fontWeight:"800"}}>Research notifications</Text>
            {notificationPreferences ? ([
              ["market_alerts","Market research updates","Changes affecting saved instruments"],
              ["security_alerts","Security alerts","Important account and access events"],
              ["system_alerts","System updates","Service availability and platform notices"],
            ] as Array<[keyof QoinNotificationPreferences,string,string]>).map(([key,label,description])=><Pressable key={key} onPress={()=>void changeNotificationPreference(key,!notificationPreferences[key])} style={{flexDirection:"row",alignItems:"center",justifyContent:"space-between",gap:10,paddingVertical:8,borderTopWidth:1,borderTopColor:"#2B3139"}}><View style={{flex:1,gap:2}}><Text style={{color: "#848E9C",fontSize:10,fontWeight:"700"}}>{label}</Text><Text style={{color: "#848E9C",fontSize:8}}>{description}</Text></View><Text style={{color:notificationPreferences[key]?"#F0B90B":"#848E9C",fontSize:9,fontWeight:"800"}}>{notificationPreferences[key]?"ON":"OFF"}</Text></Pressable>) : <Text style={{color: "#848E9C",fontSize:9}}>{notificationPreferencesStatus}</Text>}
            {notificationPreferences ? <Text style={{color: "#848E9C",fontSize:8}}>{notificationPreferencesStatus}</Text> : null}
          </View>
          <Pressable style={styles.backtestRun} onPress={() => { setProfileOpen(false); setAccountOpen(true); }}><Text style={styles.backtestRunText}>Account options</Text></Pressable>
        </ScrollView></View>
      </Modal>
      <Modal visible={notificationsOpen} transparent animationType="slide" onRequestClose={() => setNotificationsOpen(false)}>
        <View style={styles.sheetShade}><View style={[styles.notificationModal, { paddingBottom: Math.max(12, insets.bottom) }]}>
          <View style={styles.modalHeader}><View><Text style={styles.kicker}>LIVE ENGINE EVENTS</Text><Text style={styles.modalTitle}>Notifications</Text><Text style={styles.assetMeta}>{unreadNotifications} unread · saved history</Text></View><Pressable onPress={() => setNotificationsOpen(false)} style={styles.close}><Text style={styles.closeText}>×</Text></Pressable></View>
          <View style={styles.notificationActions}><Pressable disabled={notificationActionBusy || unreadNotifications === 0} onPress={() => void markAllNotificationsRead()}><Text style={styles.notificationActionText}>{notificationActionBusy ? "Saving…" : "Mark all read"}</Text></Pressable></View>
          <ScrollView style={{ flexShrink: 1 }} contentContainerStyle={styles.notificationContent}>{notifications.length ? notifications.map((item) => <View key={item.id} style={[styles.notificationItem, item.read && styles.notificationRead]}><Text style={styles.notificationMeta}>{item.kind.toUpperCase()} · {item.symbol} · {new Date(item.createdAt).toLocaleTimeString()}</Text><Text style={styles.notificationTitle}>{item.title}</Text><Text style={styles.notificationBody}>{item.body}</Text><Text style={styles.notificationPayload}>{item.details}</Text></View>) : <Text style={styles.noteCopy}>No alerts yet. Signal transitions and liquidation events from the live stream will appear here.</Text>}</ScrollView>
        </View></View>
      </Modal>
      {selected ? <View style={{flex:1,minHeight:0,backgroundColor:"#0B0E11"}}>
        {selectedMode === "live" ? <MobileMechanicsScreen initialChartOpen={openChartOnSelect} decision={vector} marketState={marketState} streamStatus={streamStatus} chartMarket={selected.market} marketProfile={selected.market === "FX" ? "forex" : selected.market === "Equities" || selected.market === "Indices" ? "stocks" : "derivatives"} mode={mode} demo={Boolean(selected.demo)} symbol={selected.engineSymbol} title={selected.name} onBack={() => { setSelected(null); setOpenChartOnSelect(false); }} onSwitchMode={(nextMode) => switchInstrumentMode(selected, nextMode)} onNavigateTab={(nextTab) => { setSelected(null); onNavigateTab?.(nextTab); }} /> : <View style={{flex:1,minHeight:0,paddingTop:insets.top+12,paddingHorizontal:16,paddingBottom:Math.max(16,insets.bottom+12)}}>
          <View style={styles.modalHeader}><View><Text style={styles.kicker}>BACKTEST</Text><Text style={styles.modalTitle}>{selected.name}</Text><Text style={styles.assetMeta}>{selected.symbol}</Text></View><View style={{ flexDirection: "row", alignItems: "center", gap: 7 }}><View style={{ flexDirection: "row", gap: 4, padding: 3, borderRadius: 20, backgroundColor: "transparent" }}><Pressable accessibilityRole="button" onPress={() => switchInstrumentMode(selected, "live")} style={{ paddingVertical: 7, paddingHorizontal: 10, borderRadius: 16, backgroundColor: "transparent" }}><Text style={{ color: "#F0B90B", fontSize: 9, fontWeight: "800" }}>Live</Text></Pressable><View style={{ paddingVertical: 7, paddingHorizontal: 10, borderRadius: 16, backgroundColor: "transparent" }}><Text style={{ color: "#F0B90B", fontSize: 9, fontWeight: "800" }}>Backtest</Text></View></View><Pressable onPress={() => setSelected(null)} style={styles.close}><Text style={styles.closeText}>×</Text></Pressable></View></View>
          <ScrollView style={{ flex: 1, minHeight: 0 }} contentContainerStyle={styles.modalContent}>
            <MobileBacktestPanel symbol={selected.engineSymbol} venue={selected.engineVenue} provider={selected.provider} market={selected.market} algorithmId={selectedAlgorithmId} algorithmVersion={selectedAlgorithm?.version||"edge-map-v1"} algorithmName={selectedAlgorithm?.display_name||selectedAlgorithmId} mode={mode} authenticated={Boolean(qoinUser)} onRequireAuth={() => requireAuthentication("Sign in to run a backtest.")} onOpenDecision={(runId,decisionId) => void openBacktestDecision(selected,runId,decisionId)} />
          </ScrollView>
        </View>}
      </View> : null}
      <Modal visible={replayMechanicsOpen && !!selected && !!replayDecisionForMechanics} transparent={false} animationType="slide" presentationStyle="fullScreen" onRequestClose={() => setReplayMechanicsOpen(false)}>
        {selected && replayDecisionForMechanics ? <SafeAreaView style={styles.modalShade}>
          <MobileMechanicsScreen decision={replayDecisionForMechanics} marketState={null} streamStatus="historical" chartMarket={selected.market} marketProfile={selected.market === "FX" ? "forex" : selected.market === "Equities" || selected.market === "Indices" ? "stocks" : "derivatives"} mode={mode} demo={false} historicalReplay symbol={selected.engineSymbol} title={selected.name} onBack={() => setReplayMechanicsOpen(false)} onNavigateTab={(nextTab) => { setReplayMechanicsOpen(false); setSelected(null); onNavigateTab?.(nextTab); }} />
        </SafeAreaView> : null}
      </Modal>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  tracePanel: { gap: 10, padding: 13, borderRadius: 16, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  mechanicsTabs: { flexDirection: "row", gap: 6, padding: 6, marginBottom: 12, borderRadius: 13, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  mechanicsTab: { flex: 1, minHeight: 36, alignItems: "center", justifyContent: "center", borderRadius: 9 },
  mechanicsTabActive: { backgroundColor: "transparent" },
  mechanicsTabText: { color: "#848E9C", fontSize: 10, fontWeight: "700" },
  mechanicsTabTextActive: { color: "#F0B90B" },
  mechanicsSetView: { gap: 13 },
  setOverlap: { flexDirection: "row", alignItems: "center", gap: 7, padding: 12, borderRadius: 11, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  setVenn: { alignItems: "center", gap: 5, padding: 10, borderRadius: 11, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  setVennUnion: { flexDirection: "row", alignItems: "center", gap: 8 },
  setOverlapSide: { flex: 1, alignItems: "center", gap: 4 },
  setOverlapMiddle: { flex: 1.1, alignItems: "center", gap: 4, paddingHorizontal: 6, borderLeftWidth: 1, borderRightWidth: 1, borderColor: "transparent" },
  setOverlapCount: { color: "#F0B90B", fontSize: 18, fontWeight: "800" },
  vectorOutputBridge: { flexDirection: "row", gap: 10, padding: 12, borderRadius: 11, backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent" },
  mobileBacktest: { gap: 11, padding: 13, borderRadius: 0, borderWidth: 0, borderColor: "transparent", backgroundColor: "#0B0E11" },
  backtestInputs: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  backtestInputWrap: { flexGrow: 1, flexBasis: "30%", minWidth: 85, gap: 5 },
  backtestInput: { borderWidth: 1, borderColor: "#2B3139", borderRadius: 6, paddingHorizontal: 9, paddingVertical: 7, color: "#EAECEF", backgroundColor: "#181A20", fontSize: 12 },
  backtestRun: { alignItems: "center", paddingVertical: 11, borderRadius: 0, backgroundColor: "#0B0E11" },
  backtestDisabled: { opacity: 0.55 },
  backtestRunText: { color: "#F0B90B", fontWeight: "800", fontSize: 11 },
  backtestRunActive: { backgroundColor: "#F0B90B" },
  backtestRunTextActive: { color: "#0B0E11" },
  backtestRecordsHeader: { gap: 3, paddingTop: 12, paddingBottom: 6 },
  backtestRecordRow: { flexDirection: "row", borderBottomWidth: 1, borderBottomColor: "#2B3139" },
  backtestRecordCell: { width: 118, paddingHorizontal: 7, paddingVertical: 8, color: "#B7BDC6", fontSize: 8 },
  backtestRecordAction: { fontWeight: "900" },
  backtestRecordHead: { color: "#EAECEF", fontWeight: "900", backgroundColor: "#181A20" },
  backtestMetrics: { flexDirection: "row", flexWrap: "wrap", gap: 7 },
  backtestMetric: { width: "48%", gap: 4, padding: 9, borderRadius: 0, backgroundColor: "#0B0E11" },
  backtestFill: { paddingVertical: 8, borderBottomWidth: 0, borderBottomColor: "transparent", gap: 4 },
  traceSource: { gap: 4, padding: 10, borderRadius: 10, backgroundColor: "transparent" },
  traceValue: { color: "#EAECEF", fontSize: 10, fontWeight: "700" },
  traceTableRow: { flexDirection: "row", borderBottomWidth: 0, borderBottomColor: "transparent" },
  traceCell: { width: 104, paddingHorizontal: 7, paddingVertical: 8, color: "#848E9C", fontSize: 8 },
  traceHead: { color: "#EAECEF", fontWeight: "800", backgroundColor: "transparent" },
  traceGateGrid: { flexDirection: "row", flexWrap: "wrap", gap: 7 },
  traceGate: { width: "48%", gap: 4, padding: 9, borderRadius: 9, backgroundColor: "transparent" },
  traceSubhead: { color: "#EAECEF", fontSize: 10, fontWeight: "800", marginTop: 5 },
  traceJson: { color: "#848E9C", backgroundColor: "transparent", padding: 9, borderRadius: 9, fontSize: 8, lineHeight: 12 },

  screen: { flex: 1, backgroundColor: "#0B0E11" },
  topActions: { flexDirection: "row", alignItems: "center", gap: 10 },
  mobileQuickActions: { height: 32, flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 6, paddingHorizontal: 12 },
  mobileQuickAction: { flex: 1, minWidth: 0, height: 32, paddingHorizontal: 2, alignItems: "center", justifyContent: "center", backgroundColor: "transparent", borderWidth: 0, borderRadius: 0 },
  mobileQuickActionActive: { backgroundColor: "transparent", borderWidth: 0 },
  mobileQuickActionText: { color: "#EAECEF", fontSize: 10, fontWeight: "700" },
  mobileQuickActionTextActive: { color: "#F0B90B" },
  brokerModalShade: { flex: 1, justifyContent: "flex-end", alignItems: "stretch", padding: 0, backgroundColor: "rgba(0,0,0,0.72)" },
  brokerModalCard: { flex: 1, width: "100%", maxWidth: "100%", maxHeight: "100%", minHeight: 0, flexShrink: 1, overflow: "hidden", borderWidth: 0, borderTopWidth: 1, borderColor: "#2B3139", borderTopLeftRadius: 20, borderTopRightRadius: 20, backgroundColor: "#0B0E11" },
  brokerModalHeader: { flexDirection: "row", alignItems: "flex-start", justifyContent: "space-between", gap: 10, paddingHorizontal: 16, paddingTop: 15, paddingBottom: 10, borderBottomWidth: 1, borderBottomColor: "#2B3139" },
  brokerModalTitle: { color: "#EAECEF", fontSize: 17, fontWeight: "800" },
  brokerModalScroll: { flex: 1, minHeight: 0, flexGrow: 1, flexShrink: 1 },
  notificationButton: { width: 32, height: 32, borderRadius: 16, backgroundColor: "transparent", alignItems: "center", justifyContent: "center" },
  notificationGlyph: { color: "#F0B90B", fontSize: 18 },
  notificationBadge: { position: "absolute", right: -5, top: -5, minWidth: 16, height: 16, paddingHorizontal: 3, borderRadius: 8, backgroundColor: "#F0B90B", alignItems: "center", justifyContent: "center" },
  notificationBadgeText: { color: "#0B0E11", fontSize: 7, fontWeight: "800" },
  notificationModal: { flex: 1, width: "100%", height: "100%", maxHeight: "100%", minHeight: 0, flexShrink: 1, backgroundColor: "#0B0E11", borderTopLeftRadius: 20, borderTopRightRadius: 20, overflow: "hidden" },
  notificationActions: { flexDirection: "row", justifyContent: "flex-end", gap: 18, paddingHorizontal: 18, paddingVertical: 10, borderBottomWidth: 0, borderBottomColor: "transparent" },
  notificationActionText: { color: "#F0B90B", fontSize: 10, fontWeight: "700" },
  notificationContent: { flexGrow: 1, padding: 14, paddingBottom: 20 },
  notificationItem: { paddingVertical: 12, borderBottomWidth: 0, borderBottomColor: "transparent" },
  notificationRead: { opacity: 0.6 },
  notificationMeta: { color: "#848E9C", fontSize: 8, fontWeight: "800" },
  notificationTitle: { color: "#EAECEF", fontSize: 11, fontWeight: "800", marginTop: 6 },
  notificationBody: { color: "#848E9C", fontSize: 9, lineHeight: 14, marginTop: 4 },
  notificationPayload: { color: "#848E9C", fontSize: 7, lineHeight: 11, marginTop: 7 },

  homeHeader: { position: "absolute", top: 0, left: 0, right: 0, zIndex: 20, backgroundColor: "#0B0E11" },
  content: { flexGrow: 1, paddingHorizontal: 12, paddingTop: 68, paddingBottom: 0 },
  topline: { height: 36, paddingHorizontal: 12, flexDirection: "row", alignItems: "center", justifyContent: "space-between", backgroundColor: "#0B0E11" },
  marketStrip: { position: "absolute", top: 60, left: 0, right: 0, zIndex: 11, height: 42, justifyContent: "center", backgroundColor: "transparent" },
  marketStripContent: { paddingHorizontal: 17, alignItems: "center", gap: 8 },
  marketChip: { minHeight: 30, justifyContent: "center", paddingHorizontal: 6, paddingVertical: 4, borderBottomWidth: 1.5, borderBottomColor: "transparent", borderRadius: 0, backgroundColor: "transparent" },
  marketChipActive: { borderBottomColor: "#F0B90B", backgroundColor: "transparent" },
  marketChipText: { color: "#848E9C", fontSize: 10, fontWeight: "500" },
  marketChipTextActive: { color: "#F0B90B" },
  brand: { color: "#F0B90B", fontSize: 15, fontWeight: "700", letterSpacing: -0.3 },
  avatar: { width: 28, height: 28, borderRadius: 14, backgroundColor: "#0B0E11", alignItems: "center", justifyContent: "center" },
  avatarText: { color: "#F0B90B", fontWeight: "800" },
  avatarImage: { width: 28, height: 28, borderRadius: 14 },
  accountShade: { flex: 1, justifyContent: "flex-end", alignItems: "stretch", padding: 0, backgroundColor: "rgba(0,0,0,0.62)" },
  accountSheet: { flex: 1, width: "100%", height: "100%", padding: 18, paddingTop: 24, borderTopLeftRadius: 20, borderTopRightRadius: 20, overflow: "hidden", backgroundColor: "#0B0E11" },
  accountIdentity: { flexDirection: "row", alignItems: "center", gap: 10, padding: 9, marginBottom: 4 },
  accountAvatar: { width: 38, height: 38, borderRadius: 19, backgroundColor: "#0B0E11", alignItems: "center", justifyContent: "center", overflow: "hidden" },
  accountAvatarImage: { width: 38, height: 38, borderRadius: 19 },
  accountName: { color: "#EAECEF", fontSize: 12, fontWeight: "800" },
  accountEmail: { color: "#848E9C", fontSize: 9, marginTop: 3 },
  accountAction: { paddingVertical: 12, paddingHorizontal: 10, borderRadius: 11 },
  accountActionText: { color: "#848E9C", fontSize: 11, fontWeight: "600" },
  profileModal: { flex: 1, width: "100%", height: "100%", maxHeight: "100%", minHeight: 0, flexGrow: 1, borderTopLeftRadius: 20, borderTopRightRadius: 20, backgroundColor: "#0B0E11", overflow: "hidden" },
  profileIdentity: { flexDirection: "row", alignItems: "center", gap: 11, paddingHorizontal: 18, paddingVertical: 16 },
  profileAvatar: { width: 44, height: 44, borderRadius: 22, backgroundColor: "#0B0E11", alignItems: "center", justifyContent: "center", overflow: "hidden" },
  profileUidLabel: { color: "#848E9C", fontSize: 8, fontWeight: "800", letterSpacing: 1, paddingHorizontal: 18, marginTop: 8 },
  profileUid: { color: "#848E9C", fontSize: 9, paddingHorizontal: 18, paddingTop: 6, paddingBottom: 15 },
  hero: { paddingTop: 24, paddingBottom: 25 },
  kicker: { color: "#F0B90B", fontSize: 9, fontWeight: "800", letterSpacing: 1.5, marginBottom: 7 },
  heroTitle: { color: "#EAECEF", fontSize: 42, lineHeight: 46, fontWeight: "800", letterSpacing: -1.7 },
  blue: { color: "#F0B90B" },
  heroCopy: { color: "#848E9C", fontSize: 12, lineHeight: 18, marginTop: 10, maxWidth: 300 },
  headingRow: { flexDirection: "row", alignItems: "flex-end", justifyContent: "space-between", marginBottom: 16 },
  heading: { color: "#EAECEF", fontSize: 24, fontWeight: "800", letterSpacing: -.5 },
  subheading: { color: "#848E9C", fontSize: 10, marginTop: 4 },
  count: { color: "#848E9C", fontSize: 8, fontWeight: "800", letterSpacing: 1 },
  exchangePicker: { marginBottom: 12, padding: 11, borderWidth: 0, borderRadius: 12, backgroundColor: "#0B0E11", gap: 7 },
  exchangeChips: { flexDirection: "row", gap: 6, paddingVertical: 4 },
  exchangeChip: { paddingHorizontal: 10, paddingVertical: 7, borderWidth: 1, borderColor: "#2B3139", borderRadius: 18, backgroundColor: "#181A20" },
  exchangeChipActive: { borderColor: "#F0B90B", backgroundColor: "#0B0E11" },
  exchangeChipText: { color: "#848E9C", fontSize: 9, fontWeight: "600" },
  exchangeChipTextActive: { color: "#F0B90B" },
  exchangeReset: { alignSelf: "flex-end", color: "#F0B90B", fontSize: 9, fontWeight: "700", paddingVertical: 3 },
  search: { width: "100%", minWidth: 0, height: 42, flexDirection: "row", alignItems: "center", borderWidth: 1, borderColor: "#2B3139", borderRadius: 8, backgroundColor: "#181A20", paddingHorizontal: 12, marginBottom: 12 },
  searchIcon: { color: "#848E9C", fontSize: 21, marginRight: 8 },
  searchInput: { flex: 1, minWidth: 0, color: "#EAECEF", fontSize: 12, paddingVertical: 0 },
  filters: { flexDirection: "row", flexWrap: "wrap", gap: 7, marginBottom: 14 },
  filter: { borderWidth: 0, borderColor: "transparent", borderRadius: 18, paddingVertical: 6, paddingHorizontal: 11, backgroundColor: "#0B0E11" },
  filterActive: { borderColor: "transparent", backgroundColor: "#0B0E11" },
  filterText: { color: "#848E9C", fontSize: 10, fontWeight: "600" },
  filterTextActive: { color: "#F0B90B" },
  coverageSection: { marginTop: 8, marginBottom: 18, paddingTop: 15, borderTopWidth: 0, borderTopColor: "transparent", borderBottomWidth: 0, borderBottomColor: "transparent", paddingBottom: 14 },
  coverageHeading: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8, marginBottom: 11 },
  coverageHeadingCopy: { flex: 1 },
  coverageSubheading: { color: "#848E9C", fontSize: 9, lineHeight: 14, marginTop: 3 },
  coverageStatus: { color: "#F0B90B", backgroundColor: "#0B0E11", borderRadius: 14, overflow: "hidden", paddingHorizontal: 8, paddingVertical: 5, fontSize: 8, fontWeight: "800" },
  coverageCard: { padding: 9, backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 12, marginBottom: 8 },
  coverageCardTop: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  coverageName: { color: "#EAECEF", fontSize: 11, fontWeight: "800" },
  coverageTag: { color: "#848E9C", fontSize: 8, textTransform: "uppercase" },
  coveragePrimary: { color: "#F0B90B", fontSize: 20, fontWeight: "800", marginVertical: 8 },
  coverageUnit: { color: "#848E9C", fontSize: 9, fontWeight: "500" },
  coverageLine: { color: "#848E9C", fontSize: 9, lineHeight: 14, marginTop: 4 },
  coverageNote: { color: "#848E9C", fontSize: 9, lineHeight: 14, marginTop: 8 },
  coverageDisclaimer: { color: "#848E9C", fontSize: 9, lineHeight: 14, marginTop: 5 },
  card: { padding: 11, backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 8, marginBottom: 9, shadowColor: "#000", shadowOpacity: 0, shadowRadius: 0, shadowOffset: { width: 0, height: 0 }, elevation: 0 },
  cardMain: { flexDirection: "row", alignItems: "center" },
  assetMark: { width: 37, height: 37, borderRadius: 12, alignItems: "center", justifyContent: "center" },
  assetMarkText: { color: "#FFFFFF", fontWeight: "800", fontSize: 15 },
  assetCopy: { flex: 1, marginLeft: 11 },
  assetName: { color: "#EAECEF", fontSize: 12, fontWeight: "700" },
  assetMeta: { color: "#848E9C", fontSize: 9, marginTop: 4 },
  arrow: { color: "#848E9C", fontSize: 17 },
  detail: { color: "#848E9C", fontSize: 9, marginTop: 8 },
  providerLine: { color: "#848E9C", fontSize: 8, marginTop: 4 },
  cardLiveRow: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", marginTop: 8 },
  cardLivePrice: { color: "#EAECEF", fontSize: 11, fontWeight: "700", fontVariant: ["tabular-nums"] },
  cardLiveDecision: { color: "#F0B90B", fontSize: 8, fontWeight: "800" },
  addButton: { marginTop: 12, alignSelf: "flex-start", paddingVertical: 5 },
  addText: { color: "#F0B90B", fontSize: 10, fontWeight: "700" },
  empty: { padding: 28, borderWidth: 0, borderStyle: "dashed", borderColor: "transparent", borderRadius: 14, alignItems: "center" },
  emptyTitle: { color: "#EAECEF", fontSize: 13, fontWeight: "700" },
  emptyCopy: { color: "#848E9C", fontSize: 10, textAlign: "center", marginTop: 6 },
  note: { marginTop: 15, padding: 14, borderWidth: 0, borderColor: "transparent", borderRadius: 12, backgroundColor: "transparent" },
  newsSection: { marginTop: 23, paddingTop: 18, borderTopWidth: 0, borderTopColor: "transparent" },
  macroSection: { marginTop: 20, paddingTop: 17, borderTopWidth: 0, borderTopColor: "transparent" },
  macroItem: { padding: 11, borderWidth: 0, borderColor: "transparent", borderRadius: 10, backgroundColor: "transparent", marginBottom: 7 },
  macroValues: { flexDirection: "row", flexWrap: "wrap", justifyContent: "space-between", gap: 8, marginTop: 7 },
  newsTitle: { color: "#EAECEF", fontSize: 19, fontWeight: "800", marginBottom: 5 },
  newsItem: { padding: 12, backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 11, marginBottom: 8 },
  newsMeta: { color: "#848E9C", fontSize: 8 },
  newsHeadline: { color: "#EAECEF", fontSize: 12, fontWeight: "700", lineHeight: 17, marginTop: 7 },
  newsSummary: { color: "#848E9C", fontSize: 10, lineHeight: 15, marginTop: 5 },
  noteTitle: { color: "#848E9C", fontSize: 11, fontWeight: "700" },
  noteCopy: { color: "#848E9C", fontSize: 10, lineHeight: 15, marginTop: 5 },
  footer: { color: "#848E9C", fontSize: 8, fontWeight: "700", letterSpacing: 1, textAlign: "center", marginTop: 25 },
  modalShade: { flex: 1, justifyContent: "flex-start", backgroundColor: "#0B0E11" },
  sheetShade: { flex: 1, justifyContent: "flex-end", backgroundColor: "rgba(0,0,0,0.68)" },
  modalCard: { flex: 1, width: "100%", height: "100%", maxHeight: "100%", backgroundColor: "#0B0E11", borderRadius: 0, overflow: "hidden" },
  modalHeader: { flexDirection: "row", justifyContent: "space-between", alignItems: "flex-start", padding: 19, borderBottomWidth: 0, borderBottomColor: "transparent", backgroundColor: "#0B0E11" },
  modalTitle: { color: "#EAECEF", fontSize: 22, fontWeight: "800" },
  close: { width: 31, height: 31, borderRadius: 0, backgroundColor: "#0B0E11", alignItems: "center", justifyContent: "center" },
  closeText: { color: "#848E9C", fontSize: 20 },
  modalContent: { flexGrow: 1, paddingHorizontal: 18, paddingTop: 15, paddingBottom: 18, backgroundColor: "#0B0E11" },
  mapTitle: { color: "#848E9C", fontSize: 12, fontWeight: "700" },
  mapCopy: { color: "#848E9C", fontSize: 10, marginTop: 4 },
  mapWrap: { width: "100%", marginTop: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 12, overflow: "hidden" },
  legend: { flexDirection: "row", flexWrap: "wrap", justifyContent: "center", gap: 12, marginVertical: 14 },
  legendItem: { flexDirection: "row", alignItems: "center", gap: 5 },
  legendDot: { width: 7, height: 7, borderRadius: 4 },
  legendText: { color: "#848E9C", fontSize: 9 },
  metric: { flexDirection: "row", justifyContent: "space-between", paddingVertical: 9, borderBottomWidth: 0, borderBottomColor: "transparent" },
  metricLabel: { color: "#848E9C", fontSize: 10, textTransform: "capitalize" },
  metricValue: { color: "#848E9C", fontSize: 10, fontWeight: "700" },
  engineMetrics: { flexDirection: "row", flexWrap: "wrap", gap: 9, marginVertical: 12 },
  engineLabel: { color: "#848E9C", fontSize: 8, textTransform: "uppercase", letterSpacing: .5 },
  engineValue: { color: "#EAECEF", fontSize: 12, fontWeight: "700", marginTop: 4 },
  attentionHint: { color: "#848E9C", fontSize: 8, marginTop: 5 },
  attentionPanel: { marginTop: 14, padding: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 11, backgroundColor: "transparent" },
  livePanel: { marginTop: 12, padding: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 11, backgroundColor: "transparent" },
  liveHeading: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", marginBottom: 9 },
  liveGrid: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  liveMetric: { width: "47%", gap: 4 },
  featureSpacePanel: { marginTop: 14, padding: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 11, backgroundColor: "transparent" },
  strategyPanel: { marginTop: 14, padding: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 11, backgroundColor: "transparent" },
  contributionPanel: { marginTop: 14, padding: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 11, backgroundColor: "transparent" },
  contributionRow: { paddingVertical: 8, borderTopWidth: 0, borderTopColor: "transparent" },
  strategyGates: { flexDirection: "row", flexWrap: "wrap", gap: 10, marginVertical: 10 },
  strategyWeightRow: { paddingVertical: 8, borderTopWidth: 0, borderTopColor: "transparent" },
  strategyWeightValues: { flexDirection: "row", justifyContent: "space-between", flexWrap: "wrap", gap: 6, marginTop: 5 },
  rawTape: { marginTop: 14, borderWidth: 0, borderColor: "transparent", borderRadius: 11, overflow: "hidden" },
  rawTapeToggle: { padding: 11, flexDirection: "row", justifyContent: "space-between", alignItems: "center", backgroundColor: "transparent" },
  rawEvent: { padding: 9, borderTopWidth: 0, borderTopColor: "transparent" },
  featureValues: { flexDirection: "row", flexWrap: "wrap", justifyContent: "space-between", gap: 7 },
  featureValue: { width: "30%", flexDirection: "row", justifyContent: "space-between" },
  attentionHeader: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8, marginBottom: 9 },
  attentionTitle: { color: "#848E9C", fontSize: 10, fontWeight: "700" },
  attentionCaption: { color: "#848E9C", fontSize: 8 },
  attentionRow: { flexDirection: "row", alignItems: "center", gap: 3, marginBottom: 3 },
  attentionRowLabel: { width: 36, color: "#848E9C", fontSize: 8, fontWeight: "700" },
  attentionAxis: { flex: 1, color: "#848E9C", fontSize: 7, fontWeight: "700", textAlign: "center" },
  attentionCell: { flex: 1, minWidth: 0, height: 25, borderRadius: 4, alignItems: "center", justifyContent: "center" },
  attentionValue: { fontSize: 8, fontVariant: ["tabular-nums"] },
  disclaimer: { color: "#848E9C", fontSize: 9, lineHeight: 14, padding: 11, backgroundColor: "transparent", borderRadius: 9, marginTop: 15 },
  modalActions: { flexDirection: "row", justifyContent: "flex-end", gap: 8, padding: 14, borderTopWidth: 0, borderTopColor: "transparent" },
  closeAction: { paddingVertical: 10, paddingHorizontal: 14, borderRadius: 0, backgroundColor: "#0B0E11" },
  closeActionText: { color: "#848E9C", fontSize: 11, fontWeight: "700" },
  saveAction: { paddingVertical: 10, paddingHorizontal: 14, borderRadius: 0, backgroundColor: "#0B0E11" },
  saveActionText: { color: "#F0B90B", fontSize: 11, fontWeight: "700" },

  cardMetaRow: { flexDirection: "row", flexWrap: "wrap", gap: 5, marginLeft: 48, marginTop: 9, marginBottom: 9 },
  cardMetaChip: { overflow: "hidden", color: "#848E9C", backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 12, paddingHorizontal: 7, paddingVertical: 4, fontSize: 7, fontWeight: "800", letterSpacing: 0.3 },
  cardMetaLive: { color: "#F0B90B", borderColor: "transparent", backgroundColor: "transparent" },
  cardPager: { flexDirection: "row", minHeight: 82, gap: 8, padding: 8, borderRadius: 13, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  cardPagerPrimary: { flex: 1, justifyContent: "center", gap: 5, minWidth: 0 },
  cardKicker: { color: "#848E9C", fontSize: 7, fontWeight: "800", letterSpacing: 1 },
  cardPagerValue: { color: "#EAECEF", fontSize: 16, fontWeight: "800", fontVariant: ["tabular-nums"] },
  cardPagerStatus: { color: "#F0B90B", fontSize: 7, fontWeight: "900", letterSpacing: 0.8 },
  cardPagerNegative: { color: "#848E9C" },
  cardPagerSecondary: { width: "39%", justifyContent: "center", gap: 4, paddingLeft: 9, borderLeftWidth: 0, borderLeftColor: "transparent" },
  cardMetaLabel: { color: "#848E9C", fontSize: 7, fontWeight: "800" },
  cardMetaValue: { color: "#848E9C", fontSize: 9, fontWeight: "700" },
  cardPagerReason: { flex: 1, justifyContent: "center", gap: 5, minWidth: 0, paddingLeft: 9, borderLeftWidth: 0, borderLeftColor: "transparent" },
  cardReasonText: { color: "#848E9C", fontSize: 8, lineHeight: 12 },
  cardPagerFooter: { flexDirection: "row", alignItems: "center", gap: 8, marginLeft: 48, marginTop: 8 },
  cardPagerDots: { flexDirection: "row", alignItems: "center", gap: 5 },
  cardPagerDot: { width: 6, height: 6, borderRadius: 4, backgroundColor: "#2B3139" },
  cardPagerDotActive: { width: 18, backgroundColor: "#F0B90B" },
  cardSwipeHint: { color: "#848E9C", fontSize: 7, fontWeight: "800", letterSpacing: 1 },


  marketChatCard: { width: "100%", minWidth: 0, marginBottom: 10, paddingTop: 12, paddingBottom: 8, backgroundColor: "transparent", borderWidth: 0, borderRadius: 0 },
  marketCardContent: { minWidth: 0, paddingHorizontal: 12 },
  marketCardMeta: { minHeight: 24, flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 10 },
  marketCardIdentity: { flex: 1, minWidth: 0, flexDirection: "row", alignItems: "center", gap: 7 },
  marketCardAvatar: { width: 24, height: 24, flexBasis: 24, borderRadius: 12, alignItems: "center", justifyContent: "center", backgroundColor: "rgba(240,185,11,0.10)" },
  marketCardAvatarText: { color: "#F0B90B", fontSize: 10, fontWeight: "800" },
  marketCardName: { flex: 1, minWidth: 0, gap: 1 },
  marketCardNameText: { color: "#EAECEF", fontSize: 14, fontWeight: "700" },
  marketCardSymbol: { color: "#848E9C", fontSize: 9, lineHeight: 12 },
  marketCardStatus: { flexShrink: 0, color: "#848E9C", fontSize: 11, fontWeight: "700" },
  marketCardStatusActive: { color: "#F0B90B" },
  marketCardSecondary: { flexDirection: "row", flexWrap: "wrap", gap: 4, marginLeft: 31, marginTop: 3 },
  marketCardSecondaryText: { color: "#848E9C", fontSize: 11, lineHeight: 14 },
  marketCardPreview: { flexDirection: "row", alignItems: "flex-start", gap: 7, marginTop: 8 },
  marketCardPreviewMark: { color: "#848E9C", fontSize: 12, paddingTop: 1 },
  marketCardPreviewCopy: { flex: 1, minWidth: 0, gap: 2 },
  marketCardPreviewLabel: { color: "#848E9C", fontSize: 10, fontWeight: "700" },
  marketCardPreviewText: { color: "#B7BDC6", fontSize: 13, lineHeight: 17 },
  marketCardResult: { flexDirection: "row", gap: 8, marginTop: 9 },
  marketCardMetric: { flex: 1, minWidth: 0, gap: 3 },
  marketCardMetricLabel: { color: "#848E9C", fontSize: 9, fontWeight: "700", lineHeight: 12 },
  marketCardMetricValue: { color: "#EAECEF", fontSize: 12, fontWeight: "700", fontVariant: ["tabular-nums"] },
  marketCardMetricAction: { color: "#F0B90B", fontSize: 12, fontWeight: "700" },
  marketCardActivity: { flexDirection: "row", flexWrap: "wrap", justifyContent: "space-between", gap: 4, marginTop: 8 },
  marketCardActivityText: { color: "#848E9C", fontSize: 10, lineHeight: 13 },
  marketCardCommentPreview: { flexDirection: "row", alignItems: "center", gap: 6, marginTop: 7 },
  marketCardCommentMark: { color: "#848E9C", fontSize: 15, lineHeight: 18 },
  marketCardCommentText: { flex: 1, minWidth: 0, color: "#B7BDC6", fontSize: 12 },
  marketCardFooter: { minWidth: 0, marginTop: 10, paddingHorizontal: 12 },
  marketCardFooterTop: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 },
  marketCardCommentPrompt: { flex: 1, minWidth: 0 },
  marketCardCommentPromptText: { color: "#B7BDC6", fontSize: 10 },
  marketCardFooterSymbol: { flexShrink: 0, color: "#848E9C", fontSize: 9 },
  marketCardActions: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 2, marginTop: 7 },
  marketCardAction: { flex: 1, minWidth: 0, minHeight: 30, flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 4 },
  marketCardActionIcon: { color: "#F0B90B", fontSize: 15, lineHeight: 18 },
  marketCardActionLabel: { color: "#848E9C", fontSize: 9 },
  marketCardActionLiked: { color: "#F6465D" },
  instrumentList: { width: "100%", gap: 0 },
  instrumentListRow: { flexDirection: "column", justifyContent: "space-between", minWidth: 0, overflow: "hidden" },
  instrumentListMain: { flex: 1, flexDirection: "row", alignItems: "center", minWidth: 0, gap: 8 },
  instrumentListCopy: { flex: 1, minWidth: 0, gap: 2 },
  instrumentListValue: { minWidth: 76, alignItems: "flex-end", gap: 3 },
  listAdd: { width: 28, height: 28, alignItems: "center", justifyContent: "center", marginLeft: 8 },
  
});
