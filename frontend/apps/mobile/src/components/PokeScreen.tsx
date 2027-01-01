import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ActivityIndicator,
  Pressable,
  ScrollView,
  StyleSheet,
  Text,
  TextInput,
  View,
} from "react-native";
import {
  getQoinCostScheduleRows,
  getQoinPokeConfig,
  getQoinPokeSession,
  getQoinPokeSessionHistory,
  saveQoinPokeConfig,
  startQoinPoke,
  pauseQoinPoke,
  resumeQoinPoke,
  stopQoinPoke,
  startQoinScanner,
  type QoinOperatingCycleConfig,
  type QoinOperatingCycleSnapshot,
  type QoinPaperAccountConfig,
  type QoinPaperSessionSnapshot,
  type QoinCostField,
} from "@qoin/core";

type Props = { onAuthRequested: () => void; initialInstrument?: { symbol: string; venue: string; quote_currency?: string } };
type PokeHistory = { decisions: Record<string, unknown>[]; trades: Record<string, unknown>[] };
type FieldProps = {
  label: string;
  value: string;
  onChangeText: (value: string) => void;
  keyboardType?: "default" | "numeric" | "decimal-pad";
  editable?: boolean;
  placeholder?: string;
};

const COLORS = {
  background: "#0B0E11",
  surface: "#181A20",
  raised: "#1E2329",
  border: "#2B3139",
  text: "#EAECEF",
  muted: "#848E9C",
  yellow: "#F0B90B",
  green: "#0ECB81",
  red: "#F6465D",
};

function Field({ label, value, onChangeText, keyboardType = "default", editable = true, placeholder }: FieldProps) {
  return (
    <View style={styles.field}>
      <Text style={styles.fieldLabel}>{label}</Text>
      <TextInput
        accessibilityLabel={label}
        value={value}
        onChangeText={onChangeText}
        keyboardType={keyboardType}
        editable={editable}
        placeholder={placeholder ?? ""}
        placeholderTextColor={COLORS.muted}
        style={[styles.input, !editable && styles.inputDisabled]}
        selectionColor={COLORS.yellow}
        autoCapitalize="none"
      />
    </View>
  );
}

function recordValue(record: Record<string, unknown>, ...keys: string[]): string {
  for (const key of keys) {
    const value = record[key];
    if (value !== undefined && value !== null && String(value).length > 0) return String(value);
  }
  return "—";
}

function money(value: number | null | undefined, currency: string): string {
  return Number.isFinite(value) ? `${currency} ${Number(value).toFixed(2)}` : "—";
}

function costFieldSummary(field?: QoinCostField | null): string {
  if (!field) return "UNAVAILABLE · no resolved provider schedule";
  const availability = field.availability.replace(/_/g, " ").toUpperCase();
  const value = field.value == null ? "—" : `${field.value} ${field.unit}`;
  const source = field.source?.toUpperCase() ?? "—";
  const override = field.override_level?.replace(/_/g, " ").toUpperCase() ?? "—";
  const reference = field.source_reference ? ` · ${field.source_reference}` : "";
  return `${availability} · ${value} · ${source} · ${override}${reference}`;
}

function initialAccount(): QoinPaperAccountConfig {
  return {
    symbol: "",
    venue: "",
    quote_currency: "",
    // No capital, notional, fees or slippage are assumed for an owner.
    // Contract and quantity increments are supplied by validated provider metadata.
    initial_cash: 0,
    notional_per_trade: 0,
    contract_multiplier: 0,
    quantity_step: 0,
    reinvest_profits: true,
    fee_bps: -1,
    slippage_bps: -1,
    stop_loss_bps: null,
    take_profit_bps: null,
    trailing_stop_bps: null,
    max_drawdown_pct_limit: null,
    activity_unit: "ticks",
    cost_overrides: {},
  };
}

function normalizeAccount(form: QoinPaperAccountConfig): QoinPaperAccountConfig {
  return {
    ...form,
    symbol: form.symbol.trim().toUpperCase(),
    venue: form.venue.trim().toLowerCase(),
    quote_currency: form.quote_currency.trim().toUpperCase(),
    initial_cash: Number(form.initial_cash),
    notional_per_trade: Number(form.notional_per_trade),
    contract_multiplier: Number(form.contract_multiplier),
    quantity_step: Number(form.quantity_step),
    fee_bps: Number(form.fee_bps),
    slippage_bps: Number(form.slippage_bps),
    stop_loss_bps: form.stop_loss_bps == null || String(form.stop_loss_bps).trim() === "" ? null : Number(form.stop_loss_bps),
    take_profit_bps: form.take_profit_bps == null || String(form.take_profit_bps).trim() === "" ? null : Number(form.take_profit_bps),
    trailing_stop_bps: form.trailing_stop_bps == null || String(form.trailing_stop_bps).trim() === "" ? null : Number(form.trailing_stop_bps),
    max_drawdown_pct_limit: form.max_drawdown_pct_limit == null || String(form.max_drawdown_pct_limit).trim() === "" ? null : Number(form.max_drawdown_pct_limit),
    execution_latency_ms: form.execution_latency_ms == null ? undefined : Number(form.execution_latency_ms),
    max_order_age_ms: form.max_order_age_ms == null ? undefined : Number(form.max_order_age_ms),
    activity_threshold: form.activity_threshold == null ? null : Number(form.activity_threshold),
    cost_overrides: {
      ...form.cost_overrides,
      funding_bps_per_interval: form.cost_overrides?.funding_bps_per_interval == null
        ? undefined : Number(form.cost_overrides.funding_bps_per_interval),
    },
  };
}

function validAccount(account: QoinPaperAccountConfig): boolean {
  const optionalStops = [account.stop_loss_bps, account.take_profit_bps, account.trailing_stop_bps];
  return account.symbol.length > 0 && account.venue.length > 0
    && [account.initial_cash, account.notional_per_trade, account.fee_bps, account.slippage_bps].every(Number.isFinite)
    && account.initial_cash > 0 && account.notional_per_trade > 0 && account.notional_per_trade <= account.initial_cash
    && account.fee_bps >= 0 && account.fee_bps <= 100
    && account.slippage_bps >= 0 && account.slippage_bps <= 100
    && (account.cost_overrides?.funding_bps_per_interval == null
      || (Number.isFinite(account.cost_overrides.funding_bps_per_interval)
        && Math.abs(account.cost_overrides.funding_bps_per_interval) < 10_000))
    && optionalStops.every(value => value == null || (Number.isFinite(value) && value > 0 && value <= 10_000))
    && (account.max_drawdown_pct_limit == null || (Number.isFinite(account.max_drawdown_pct_limit) && account.max_drawdown_pct_limit > 0 && account.max_drawdown_pct_limit <= 100))
    && (account.execution_latency_ms == null || (Number.isInteger(account.execution_latency_ms) && account.execution_latency_ms >= 0 && account.execution_latency_ms <= 60_000))
    && (account.max_order_age_ms == null || (Number.isInteger(account.max_order_age_ms) && account.max_order_age_ms >= 1_000 && account.max_order_age_ms <= 86_400_000))
    ;
}

export default function PokeScreen({ onAuthRequested, initialInstrument }: Props) {
  const [cycle, setCycle] = useState<QoinOperatingCycleSnapshot | null>(null);
  const [paper, setPaper] = useState<QoinPaperSessionSnapshot | null>(null);
  const [history, setHistory] = useState<PokeHistory | null>(null);
  const [forms, setForms] = useState<QoinPaperAccountConfig[]>([initialAccount()]);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [minimumObservations, setMinimumObservations] = useState("30");
  const [minimumSignalEvaluations, setMinimumSignalEvaluations] = useState("8");
  const [sessionMinutes, setSessionMinutes] = useState("0");
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(true);
  const [status, setStatus] = useState("");
  const loaded = useRef(false);
  // Ignore out-of-order polling responses so a delayed snapshot cannot undo
  // a newer lifecycle transition or overwrite the current owner's state.
  const refreshSequence = useRef(0);
  const authRequested = useRef(false);
  const requestAuth = useCallback(() => {
    if (authRequested.current) return;
    authRequested.current = true;
    onAuthRequested();
  }, [onAuthRequested]);

  const refresh = useCallback(async (hydrateForm: boolean) => {
    const sequence = ++refreshSequence.current;
    let result: [QoinOperatingCycleSnapshot, QoinPaperSessionSnapshot, PokeHistory];
    try {
      result = await Promise.all([
        getQoinPokeConfig(),
        getQoinPokeSession(),
        getQoinPokeSessionHistory({ limit: 10 }),
      ]);
    } catch (error) {
      if (sequence !== refreshSequence.current) return false;
      throw error;
    }
    if (sequence !== refreshSequence.current) return false;
    const [nextCycle, nextPaper, nextHistory] = result;
    setCycle(nextCycle);
    setPaper(nextPaper);
    setHistory(nextHistory);
    if (hydrateForm || !loaded.current) {
      setMinimumObservations(String(nextCycle.config.minimum_observations));
      setMinimumSignalEvaluations(String(nextCycle.config.minimum_signal_evaluations));
      setSessionMinutes(String(nextCycle.config.session_minutes));
      const savedAccounts = nextCycle.config.paper_accounts;
      const seed = initialInstrument ? {
        ...initialAccount(),
        symbol: initialInstrument.symbol.trim().toUpperCase(),
        venue: initialInstrument.venue.trim().toLowerCase(),
        quote_currency: (initialInstrument.quote_currency ?? "").trim().toUpperCase(),
      } : initialAccount();
      // Keep saved Poke account choices authoritative. Only seed the card's
      // selected instrument when this owner has not configured Poke accounts.
      setForms(savedAccounts.length ? savedAccounts.map(saved => ({ ...initialAccount(), ...saved })) : [seed]);
      setSelectedIndex(0);
      loaded.current = true;
    }
    return true;
  }, [initialInstrument?.symbol, initialInstrument?.venue, initialInstrument?.quote_currency]);

  useEffect(() => {
    let active = true;
    const load = async (hydrateForm: boolean) => {
      try {
        const applied = await refresh(hydrateForm);
        if (active && applied) {
          authRequested.current = false;
          setStatus("");
          setLoading(false);
        }
      } catch (error) {
        if (active) {
          const message = error instanceof Error ? error.message : "Poke status is unavailable.";
          setStatus(message);
          if (/unauthori[sz]ed|sign.?in|session expired/i.test(message)) requestAuth();
          setLoading(false);
        }
      }
    };
    void load(true);
    const timer = setInterval(() => { if (active) void load(false); }, 5000);
    return () => {
      active = false;
      refreshSequence.current += 1;
      clearInterval(timer);
    };
  }, [refresh, requestAuth]);

  const paused = Boolean(cycle?.paused);
  const running = Boolean(cycle?.active && !paused);
  const locked = running || paused;
  const normalizedAccounts = useMemo(() => forms.map(normalizeAccount), [forms]);
  const form = forms[selectedIndex] ?? forms[0] ?? initialAccount();
  const account = normalizedAccounts[selectedIndex] ?? normalizedAccounts[0] ?? normalizeAccount(initialAccount());

  const valid = useMemo(() => {
    const durations = [Number(minimumObservations), Number(minimumSignalEvaluations), Number(sessionMinutes)];
    return durations.every(Number.isInteger)
      && durations[0] >= 1 && durations[0] <= 1_000_000
      && durations[1] >= 1 && durations[1] <= 1_000_000
      && durations[2] >= 0 && durations[2] <= 1440
      && normalizedAccounts.length > 0
      && new Set(normalizedAccounts.map(item => `${item.venue}:${item.symbol}`)).size === normalizedAccounts.length
      && normalizedAccounts.every(validAccount);
  }, [minimumObservations, minimumSignalEvaluations, sessionMinutes, normalizedAccounts]);

  const change = <K extends keyof QoinPaperAccountConfig,>(key: K, value: QoinPaperAccountConfig[K]) => {
    setForms(current => current.map((item, index) => index === selectedIndex ? { ...item, [key]: value } : item));
  };
  const changeFundingOverride = (value: string) => {
    setForms(current => current.map((item, index) => index === selectedIndex
      ? { ...item, cost_overrides: {
          ...item.cost_overrides,
          funding_bps_per_interval: value.trim() ? Number(value) : undefined,
        } }
      : item));
  };
  const addAccount = () => {
    const next = {
      ...initialAccount(),
      venue: form.venue,
      quote_currency: form.quote_currency,
      fee_bps: form.fee_bps,
      slippage_bps: form.slippage_bps,
      initial_cash: form.initial_cash,
      notional_per_trade: form.notional_per_trade,
      cost_overrides: { ...form.cost_overrides },
    };
    setForms(current => [...current, next]);
    setSelectedIndex(forms.length);
  };
  const removeAccount = () => {
    if (forms.length <= 1 || locked) return;
    const next = forms.filter((_, index) => index !== selectedIndex);
    setForms(next);
    setSelectedIndex(Math.min(selectedIndex, next.length - 1));
  };

  const act = async (action: "configure" | "start" | "pause" | "resume" | "stop") => {
    if (busy) return;
    if ((action === "configure" || action === "start") && !valid) {
      setStatus("Check the symbol, venue, currency, capital, notional, quantity and cost assumptions.");
      return;
    }
    setBusy(true);
    setStatus("");
    try {
      const config: QoinOperatingCycleConfig = {
        minimum_observations: Number(minimumObservations),
        minimum_signal_evaluations: Number(minimumSignalEvaluations),
        session_minutes: Number(sessionMinutes),
        mode: "paper",
        paper_accounts: normalizedAccounts,
      };
      if (action === "configure") {
        await saveQoinPokeConfig(config);
      } else if (action === "start") {
        await saveQoinPokeConfig(config);
        await startQoinPoke();
        try {
          await startQoinScanner();
        } catch (scannerError) {
          try { await stopQoinPoke(); }
          catch (rollbackError) {
            throw new Error(`Scanner could not start (${scannerError instanceof Error ? scannerError.message : "unknown error"}); Poke rollback could not be confirmed (${rollbackError instanceof Error ? rollbackError.message : "unknown error"}).`);
          }
          throw scannerError;
        }
      } else if (action === "pause") {
        await pauseQoinPoke();
      } else if (action === "resume") {
        await resumeQoinPoke();
        try {
          await startQoinScanner();
        } catch (scannerError) {
          try { await pauseQoinPoke(); }
          catch (rollbackError) {
            throw new Error(`Scanner could not resume (${scannerError instanceof Error ? scannerError.message : "unknown error"}); Poke pause rollback could not be confirmed (${rollbackError instanceof Error ? rollbackError.message : "unknown error"}).`);
          }
          throw scannerError;
        }
      } else {
        await stopQoinPoke();
      }
      await refresh(true);
      // An accepted mutation is not proof of a running session. Confirm the
      // durable owner-scoped snapshots before displaying a success message.
      const [confirmedCycle, confirmedPaper] = await Promise.all([
        getQoinPokeConfig(), getQoinPokeSession(),
      ]);
      const lifecycleConfirmed =
        action === "start" || action === "resume"
          ? confirmedPaper.active && !confirmedPaper.paused
          : action === "pause"
            ? confirmedPaper.paused
            : action === "stop"
              ? !confirmedPaper.active && !confirmedPaper.paused
              : true;
      if (!lifecycleConfirmed) {
        throw new Error("Poke request was accepted, but the authoritative backend snapshot does not confirm the requested state.");
      }
      if (action === "configure" && JSON.stringify(confirmedCycle.config.paper_accounts) !== JSON.stringify(config.paper_accounts)) {
        throw new Error("Poke configuration was accepted, but the saved owner configuration could not be confirmed.");
      }
      setCycle(confirmedCycle);
      setPaper(confirmedPaper);
      authRequested.current = false;
      setStatus(action === "stop" ? "Poke stopped and confirmed by the backend. Scanner remains available." : action === "start" ? "Poke started and confirmed by the backend." : action === "pause" ? "Poke paused and confirmed by the backend." : action === "resume" ? "Poke resumed and confirmed by the backend." : "Poke configuration saved and confirmed by the backend.");
    } catch (error) {
      const message = error instanceof Error ? error.message : "Poke action failed.";
      setStatus(message);
      await refresh(true).catch(() => undefined);
      if (/unauthori[sz]ed|sign.?in|session expired/i.test(message)) requestAuth();
    } finally {
      setBusy(false);
    }
  };

  const selectedAccount = paper?.accounts?.find(item =>
    item.symbol.toUpperCase() === account.symbol.toUpperCase()
      && item.venue.toLowerCase() === account.venue.toLowerCase()
  ) ?? paper?.accounts?.[selectedIndex];
  const orderHistory = selectedAccount?.order_history ?? (selectedAccount?.latest_order ? [selectedAccount.latest_order] : []);
  const recentOrders = [...orderHistory].slice(-5).reverse();
  const selectedSymbol = account.symbol.toUpperCase();
  const selectedVenue = account.venue.toLowerCase();
  const matchesSelectedInstrument = (item: Record<string, unknown>) => {
    const itemSymbol = recordValue(item, "symbol", "instrument_id").toUpperCase();
    const itemVenue = recordValue(item, "venue", "provider_id").toLowerCase();
    return (!selectedSymbol || itemSymbol === selectedSymbol)
      && (!selectedVenue || itemVenue === "—" || itemVenue === selectedVenue);
  };
  const recentDecisions = (history?.decisions ?? []).filter(matchesSelectedInstrument).slice(0, 5);
  const recentTrades = (history?.trades ?? []).filter(matchesSelectedInstrument).slice(0, 5);
  const currency = (selectedAccount?.quote_currency ?? account.quote_currency) || "—";

  if (loading && !cycle) {
    return <View style={styles.loading}><ActivityIndicator color={COLORS.yellow} size="large" /><Text style={styles.muted}>Loading Poke session…</Text></View>;
  }

  return (
    <ScrollView style={styles.root} contentContainerStyle={styles.content} keyboardShouldPersistTaps="handled">
      <View style={styles.header}>
        <View style={styles.headerCopy}>
          <Text style={styles.eyebrow}>RESEARCH OPERATIONS</Text>
          <Text style={styles.title}>Poke</Text>
          <Text style={styles.subtitle}>Live market observations with isolated simulated execution.</Text>
        </View>
        <View style={styles.phasePill}><Text style={styles.phaseText}>{(cycle?.phase ?? "not_loaded").replace(/_/g, " ").toUpperCase()}</Text></View>
      </View>

      <View style={styles.notice}>
        <Text style={styles.noticeTitle}>Paper-only execution</Text>
        <Text style={styles.noticeText}>Poke uses provider market data and its own virtual account ledger. Live execution is disabled by the server contract; no broker orders are sent.</Text>
      </View>

      <View style={styles.section}>
        <Text style={styles.sectionTitle}>Session configuration</Text>
        <View style={styles.accountTabs}>
          {forms.map((item, index) => (
            <Pressable key={index} disabled={busy} onPress={() => setSelectedIndex(index)} style={[styles.accountChip, selectedIndex === index && styles.accountChipActive]}>
              <Text style={[styles.accountChipText, selectedIndex === index && styles.accountChipTextActive]}>{item.symbol.trim() || `Instrument ${index + 1}`}</Text>
            </Pressable>
          ))}
          <Pressable disabled={busy || locked} onPress={addAccount} style={[styles.accountChip, (busy || locked) && styles.disabled]}>
            <Text style={styles.accountChipText}>+ ADD</Text>
          </Pressable>
          <Pressable disabled={busy || locked || forms.length <= 1} onPress={removeAccount} style={[styles.accountChip, (busy || locked || forms.length <= 1) && styles.disabled]}>
            <Text style={styles.accountChipText}>REMOVE</Text>
          </Pressable>
        </View>
        <Text style={styles.fieldLabel}>Instrument {selectedIndex + 1} of {forms.length}</Text>
        <View style={styles.fields}>
          <Field label="Minimum market observations" value={minimumObservations} onChangeText={setMinimumObservations} keyboardType="numeric" editable={!locked && !busy} />
          <Field label="Minimum signal evaluations" value={minimumSignalEvaluations} onChangeText={setMinimumSignalEvaluations} keyboardType="numeric" editable={!locked && !busy} />
          <Field label="Session cap (0 = continuous)" value={sessionMinutes} onChangeText={setSessionMinutes} keyboardType="numeric" editable={!locked && !busy} />
          <Field label="Symbol" value={form.symbol} onChangeText={value => change("symbol", value)} editable={!locked && !busy} placeholder="Provider symbol" />
          <Field label="Venue / provider ID" value={form.venue} onChangeText={value => change("venue", value)} editable={!locked && !busy} placeholder="Linked provider ID" />
          <Field label="Starting capital" value={String(form.initial_cash)} onChangeText={value => change("initial_cash", Number(value))} keyboardType="decimal-pad" editable={!locked && !busy} />
          <Field label="Entry notional" value={String(form.notional_per_trade)} onChangeText={value => change("notional_per_trade", Number(value))} keyboardType="decimal-pad" editable={!locked && !busy} />
          <Field label="Fee (bps; enter 0 if none)" value={form.fee_bps < 0 ? "" : String(form.fee_bps)} onChangeText={value => change("fee_bps", value.trim() ? Number(value) : -1)} keyboardType="decimal-pad" editable={!locked && !busy} placeholder="Required" />
          <Field label="Slippage (bps; enter 0 if none)" value={form.slippage_bps < 0 ? "" : String(form.slippage_bps)} onChangeText={value => change("slippage_bps", value.trim() ? Number(value) : -1)} keyboardType="decimal-pad" editable={!locked && !busy} placeholder="Required" />
          <Field label="Funding override (bps / interval; blank = provider schedule)" value={form.cost_overrides?.funding_bps_per_interval == null ? "" : String(form.cost_overrides.funding_bps_per_interval)} onChangeText={changeFundingOverride} keyboardType="decimal-pad" editable={!locked && !busy} placeholder="Optional" />
          <Field label="Stop loss (bps)" value={form.stop_loss_bps == null ? "" : String(form.stop_loss_bps)} onChangeText={value => change("stop_loss_bps", value.trim() ? Number(value) : null)} keyboardType="decimal-pad" editable={!locked && !busy} placeholder="Optional" />
          <Field label="Take profit (bps)" value={form.take_profit_bps == null ? "" : String(form.take_profit_bps)} onChangeText={value => change("take_profit_bps", value.trim() ? Number(value) : null)} keyboardType="decimal-pad" editable={!locked && !busy} placeholder="Optional" />
          <Field label="Trailing stop (bps)" value={form.trailing_stop_bps == null ? "" : String(form.trailing_stop_bps)} onChangeText={value => change("trailing_stop_bps", value.trim() ? Number(value) : null)} keyboardType="decimal-pad" editable={!locked && !busy} placeholder="Optional" />
          <Field label="Max drawdown exit (%)" value={form.max_drawdown_pct_limit == null ? "" : String(form.max_drawdown_pct_limit)} onChangeText={value => change("max_drawdown_pct_limit", value.trim() ? Number(value) : null)} keyboardType="decimal-pad" editable={!locked && !busy} placeholder="Optional; 0.01–100" />
          <Field label="Execution latency (ms)" value={form.execution_latency_ms == null ? "" : String(form.execution_latency_ms)} onChangeText={value => change("execution_latency_ms", value.trim() ? Number(value) : undefined)} keyboardType="numeric" editable={!locked && !busy} placeholder="Optional" />
          <Field label="Max order age (ms)" value={form.max_order_age_ms == null ? "" : String(form.max_order_age_ms)} onChangeText={value => change("max_order_age_ms", value.trim() ? Number(value) : undefined)} keyboardType="numeric" editable={!locked && !busy} placeholder="Optional" />
          </View>
        <View style={styles.segment}>
          <Text style={styles.fieldLabel}>Provider metadata supplies quote currency, contract multiplier, quantity increment and activity unit/threshold. Missing or invalid metadata blocks Poke.</Text>
          <Text style={[styles.fieldLabel, { marginLeft: 10 }]}>Reinvest profits</Text>
          {([true, false] as const).map(value => (
            <Pressable key={String(value)} disabled={locked || busy} onPress={() => change("reinvest_profits", value)} style={[styles.segmentButton, form.reinvest_profits === value && styles.segmentButtonActive, locked && styles.disabled]}>
              <Text style={[styles.segmentText, form.reinvest_profits === value && styles.segmentTextActive]}>{value ? "YES" : "NO"}</Text>
            </Pressable>
          ))}
        </View>
        <View style={styles.actions}>
          <ActionButton label="Save configuration" disabled={busy || locked} onPress={() => void act("configure")} secondary />
          <ActionButton label="Start Poke" disabled={busy || locked || !valid} onPress={() => void act("start")} />
          {running ? <ActionButton label="Pause" disabled={busy} onPress={() => void act("pause")} secondary /> : paused ? <ActionButton label="Resume" disabled={busy} onPress={() => void act("resume")} secondary /> : null}
          <ActionButton label="Stop" disabled={busy || (!running && !paused)} onPress={() => void act("stop")} secondary />
        </View>
        {busy ? <ActivityIndicator color={COLORS.yellow} style={styles.inlineSpinner} /> : null}
        {status ? <Text accessibilityLiveRegion="polite" style={styles.status}>{status}</Text> : null}
      </View>

      {cycle ? (
        <View style={styles.section}>
          <Text style={styles.sectionTitle}>Cycle status</Text>
          <View style={styles.metrics}>
            <Metric label="Session cap" value={cycle.config.session_minutes === 0 ? "Until stopped" : `${Math.max(0, Math.ceil(cycle.phase_seconds_remaining / 60))} min`} />
            <Metric label="Elapsed" value={`${Math.floor(cycle.elapsed_seconds / 60)} min`} />
            <Metric label="Observations" value={String(cycle.observations)} />
            <Metric label="Evaluations" value={String(cycle.signal_evaluations)} />
            <Metric label="BUY / SELL / WAIT" value={`${cycle.buy_signals} / ${cycle.sell_signals} / ${cycle.wait_signals}`} />
            <Metric label="Mean alignment" value={cycle.mean_alignment?.toFixed(4) ?? "—"} />
          </View>
        </View>
      ) : null}

      <View style={styles.section}>
        <Text style={styles.sectionTitle}>Virtual account</Text>
        {selectedAccount ? (
          <>
            <View style={styles.metrics}>
              <Metric label="Equity" value={money(selectedAccount.equity, currency)} />
              <Metric label="Net P&L" value={money(selectedAccount.net_pnl, currency)} tone={selectedAccount.net_pnl >= 0 ? "positive" : "negative"} />
              <Metric label="Realized" value={money(selectedAccount.realized_pnl, currency)} />
              <Metric label="Unrealized" value={money(selectedAccount.unrealized_pnl, currency)} />
              <Metric label="Drawdown" value={`${selectedAccount.max_drawdown_pct.toFixed(2)}%`} />
              <Metric label="Drawdown exit limit" value={selectedAccount.max_drawdown_pct_limit == null ? "Disabled" : `${selectedAccount.max_drawdown_pct_limit.toFixed(2)}%`} />
              <Metric label="Risk halt" value={selectedAccount.risk_halt_active ? "Active" : "Clear"} />
              <Metric label="Fees paid" value={money(selectedAccount.fees_paid, currency)} />
              <Metric label="Funding paid / received" value={money(selectedAccount.funding_paid, currency)} />
              <Metric label="Funding cost source" value={selectedAccount.cost_schedule?.funding?.source ?? selectedAccount.cost_schedule?.funding?.availability ?? "unavailable"} />
              <Metric label="Events / decisions" value={`${selectedAccount.events} / ${selectedAccount.decisions}`} />
              <Metric label="Entries / exits" value={`${selectedAccount.entries} / ${selectedAccount.exits}`} />
              <Metric label="Wins / losses" value={`${selectedAccount.wins} / ${selectedAccount.losses}`} />
              <Metric label="Win rate" value={`${selectedAccount.win_rate_pct.toFixed(1)}%`} />
              <Metric label="Adaptive edge" value={selectedAccount.adaptive_edge_status ?? "warming up"} />
              <Metric label="Poke action" value={(selectedAccount.latest_decision_action ?? recordValue(selectedAccount.latest_adaptive_decision ?? {}, "action")).toUpperCase()} />
              <Metric label="Decision authority" value={selectedAccount.latest_decision_authority ?? "none"} />
              <Metric label="Pending exit" value={selectedAccount.pending_exit_reason?.replace(/_/g, " ") ?? "—"} />
              <Metric label="Scanner decision" value={selectedAccount.latest_scanner_decision_id?.slice(0, 16) ?? "—"} />
              <Metric label="Scanner decision time" value={selectedAccount.latest_scanner_decision_at_ms ? new Date(selectedAccount.latest_scanner_decision_at_ms).toLocaleTimeString() : "—"} />
              <Metric label="Last provider event" value={selectedAccount.last_event_ts_ms ? new Date(selectedAccount.last_event_ts_ms).toLocaleString() : "—"} />
              <Metric label="Matured outcomes" value={recordValue(selectedAccount.latest_adaptive_decision ?? {}, "directional_outcomes_matured") === "—" ? "0" : recordValue(selectedAccount.latest_adaptive_decision ?? {}, "directional_outcomes_matured")} />
            </View>
            <Text style={styles.accountIdentity}>{selectedAccount.venue} · {selectedAccount.symbol} · {selectedAccount.quote_currency}</Text>
            {selectedAccount.latest_decision_reason ? <Text style={styles.rowSub}>Latest decision: {selectedAccount.latest_decision_reason}</Text> : null}
            {selectedAccount.latest_scanner_decision_event_id ? <Text style={styles.rowSub}>Scanner source event: {selectedAccount.latest_scanner_decision_event_id}</Text> : null}
            <View style={styles.rowCard}>
              <Text style={styles.rowTitle}>Transaction-cost provenance</Text>
              {selectedAccount.cost_schedule ? getQoinCostScheduleRows(selectedAccount.cost_schedule).map(row => (
                <View key={row.key} style={styles.rowCopy}>
                  <Text style={styles.rowSub}>{row.label}: {row.valueLabel} · {row.sourceLabel ?? "Unverified"} · {row.overrideLabel}</Text>
                  <Text style={styles.rowSub}>{row.sourceReference}</Text>
                </View>
              )) : <Text style={styles.rowSub}>No persisted provider cost schedule is available. New entries must remain blocked.</Text>}
              {selectedAccount.funding_cost_history?.slice(-3).reverse().map(record => (
                <Text key={record.event_id} style={styles.rowSub}>Funding {record.source} · {record.interval_count} interval(s) · {money(record.amount, currency)} · {record.source_reference}</Text>
              ))}
            </View>
            <View style={styles.costSchedule}>
              <Text style={styles.rowTitle}>Resolved cost schedule</Text>
              {selectedAccount.cost_schedule ? (
                <>
                  {([
                    ["Commission", selectedAccount.cost_schedule.commission],
                    ["Spread", selectedAccount.cost_schedule.spread],
                    ["Slippage", selectedAccount.cost_schedule.slippage],
                    ["Funding / financing", selectedAccount.cost_schedule.funding],
                    ["Initial margin", selectedAccount.cost_schedule.initial_margin],
                    ["Maintenance margin", selectedAccount.cost_schedule.maintenance_margin],
                    ["Leverage", selectedAccount.cost_schedule.leverage],
                  ] as [string, QoinCostField][]).map(([label, field]) => (
                    <View key={label} style={styles.costRow}>
                      <Text style={styles.costLabel}>{label}</Text>
                      <Text style={styles.costValue}>{costFieldSummary(field)}</Text>
                    </View>
                  ))}
                </>
              ) : <Text style={styles.empty}>Cost schedule has not been resolved. Reconfigure this account before relying on execution-cost estimates.</Text>}
            </View>
            {selectedAccount.open_position ? (
              <View style={styles.rowCard}>
                <View style={styles.rowCopy}>
                  <Text style={styles.rowTitle}>Open simulated position</Text>
                  <Text style={styles.rowSub}>
                    {recordValue(selectedAccount.open_position, "quantity")} units · entry {recordValue(selectedAccount.open_position, "entry_price")}
                  </Text>
                  <Text style={styles.rowSub}>
                    Stop {recordValue(selectedAccount.open_position, "stop_loss_price")} · target {recordValue(selectedAccount.open_position, "take_profit_price")} · trail {recordValue(selectedAccount.open_position, "trailing_stop_price")}
                  </Text>
                  <Text style={styles.rowSub}>Funding accrued: {money(Number(selectedAccount.open_position.funding_paid ?? 0), currency)}
                  </Text>
                  <Text style={styles.rowSub}>Entry edge: {recordValue(selectedAccount.open_position, "adaptive_edge_id")}</Text>
                  {selectedAccount.pending_exit_reason ? <Text style={styles.rowSub}>Exit pending: {selectedAccount.pending_exit_reason.replace(/_/g, " ")}</Text> : null}
                </View>
                <Text style={styles.orderStatus}>OPEN</Text>
              </View>
            ) : <Text style={styles.empty}>No open simulated position.</Text>}
          </>
        ) : <Text style={styles.empty}>Save the selected paper instrument to initialize its virtual ledger.</Text>}
      </View>

      <View style={styles.section}>
        <Text style={styles.sectionTitle}>Simulated order lifecycle</Text>
        {recentOrders.length ? recentOrders.map(order => (
          <View key={order.order_id} style={styles.rowCard}>
            <View style={styles.rowCopy}>
              <Text style={styles.rowTitle}>{order.side.toUpperCase()} · {order.order_id.slice(0, 12)}</Text>
              <Text style={styles.rowSub}>{order.filled_quantity ?? 0} filled / {order.remaining_quantity ?? 0} remaining · avg {order.average_fill_price?.toFixed(6) ?? "—"} · fee {money(order.fees_paid, currency)}</Text>
              {order.reject_reason ? <Text style={styles.rowSub}>{order.reject_reason.replace(/_/g, " ")}</Text> : null}
            </View>
            <Text style={styles.orderStatus}>{order.status.replace(/_/g, " ").toUpperCase()}</Text>
          </View>
        )) : <Text style={styles.empty}>No simulated orders recorded yet.</Text>}
      </View>

      <View style={styles.section}>
        <Text style={styles.sectionTitle}>Recent decisions</Text>
        {recentDecisions.length ? recentDecisions.map((decision, index) => (
          <View key={recordValue(decision, "decision_id", "event_id") + index} style={styles.rowCard}>
            <View style={styles.rowCopy}>
              <Text style={styles.rowTitle}>{recordValue(decision, "symbol", "instrument_id")} · {recordValue(decision, "action", "decision", "direction")}</Text>
              <Text style={styles.rowSub}>Score {recordValue(decision, "score", "directional_score")} · {recordValue(decision, "created_at_ms", "timestamp_ms")}</Text>
              {recordValue(decision, "reason", "rationale") !== "—" ? <Text style={styles.rowSub}>{recordValue(decision, "reason", "rationale")}</Text> : null}
              {recordValue(decision, "decision_authority") !== "—" ? <Text style={styles.rowSub}>Source: {recordValue(decision, "decision_authority")}</Text> : null}
            </View>
            <Text style={styles.orderStatus}>{recordValue(decision, "edge_status", "adaptive_edge_status")}</Text>
          </View>
        )) : <Text style={styles.empty}>No decisions recorded yet.</Text>}
      </View>

      <View style={styles.section}>
        <Text style={styles.sectionTitle}>Recent trades</Text>
        {recentTrades.length ? recentTrades.map((trade, index) => (
          <View key={recordValue(trade, "trade_id", "position_id") + index} style={styles.rowCard}>
            <View style={styles.rowCopy}>
              <Text style={styles.rowTitle}>{recordValue(trade, "symbol", "instrument_id")} · {recordValue(trade, "side", "direction")}</Text>
              <Text style={styles.rowSub}>{recordValue(trade, "entry_price")} → {recordValue(trade, "exit_price")} · {recordValue(trade, "status")}</Text>
            </View>
            <Text style={styles.orderStatus}>{recordValue(trade, "net_pnl", "pnl")}</Text>
          </View>
        )) : <Text style={styles.empty}>No trades recorded yet.</Text>}
      </View>
    </ScrollView>
  );
}

function ActionButton({ label, disabled, onPress, secondary = false }: { label: string; disabled: boolean; onPress: () => void; secondary?: boolean }) {
  return (
    <Pressable accessibilityRole="button" accessibilityState={{ disabled }} disabled={disabled} onPress={onPress} style={[styles.button, secondary && styles.buttonSecondary, disabled && styles.disabled]}>
      <Text style={[styles.buttonText, secondary && styles.buttonTextSecondary]}>{label}</Text>
    </Pressable>
  );
}

function Metric({ label, value, tone }: { label: string; value: string; tone?: "positive" | "negative" }) {
  return (
    <View style={styles.metric}>
      <Text style={styles.metricLabel}>{label}</Text>
      <Text style={[styles.metricValue, tone === "positive" && { color: COLORS.green }, tone === "negative" && { color: COLORS.red }]}>{value}</Text>
    </View>
  );
}

const styles = StyleSheet.create({
  root: { flex: 1, backgroundColor: COLORS.background },
  content: { padding: 16, paddingBottom: 132, gap: 14 },
  loading: { flex: 1, backgroundColor: COLORS.background, alignItems: "center", justifyContent: "center", gap: 12 },
  header: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 12 },
  headerCopy: { flex: 1 },
  eyebrow: { color: COLORS.yellow, fontSize: 10, letterSpacing: 1.4, fontWeight: "700" },
  title: { color: COLORS.text, fontSize: 25, fontWeight: "700", marginTop: 4 },
  subtitle: { color: COLORS.muted, fontSize: 12, marginTop: 4, lineHeight: 18 },
  phasePill: { borderWidth: 1, borderColor: COLORS.border, backgroundColor: COLORS.raised, borderRadius: 16, paddingHorizontal: 10, paddingVertical: 7 },
  phaseText: { color: COLORS.yellow, fontSize: 9, fontWeight: "700" },
  notice: { backgroundColor: COLORS.raised, borderColor: COLORS.border, borderWidth: 1, borderRadius: 12, padding: 12, gap: 4 },
  noticeTitle: { color: COLORS.yellow, fontSize: 12, fontWeight: "700" },
  noticeText: { color: COLORS.muted, fontSize: 11, lineHeight: 17 },
  section: { backgroundColor: COLORS.surface, borderColor: COLORS.border, borderWidth: 1, borderRadius: 14, padding: 13, gap: 12 },
  sectionTitle: { color: COLORS.text, fontSize: 14, fontWeight: "700" },
  accountTabs: { flexDirection: "row", flexWrap: "wrap", gap: 6 },
  accountChip: { borderWidth: 1, borderColor: COLORS.border, backgroundColor: COLORS.raised, borderRadius: 8, paddingHorizontal: 9, paddingVertical: 7 },
  accountChipActive: { borderColor: COLORS.yellow, backgroundColor: "#2B2412" },
  accountChipText: { color: COLORS.muted, fontSize: 9, fontWeight: "700" },
  accountChipTextActive: { color: COLORS.yellow },
  fields: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  field: { width: "48%", minWidth: 132, gap: 5 },
  fieldLabel: { color: COLORS.muted, fontSize: 10, fontWeight: "600" },
  input: { color: COLORS.text, backgroundColor: COLORS.raised, borderColor: COLORS.border, borderWidth: 1, borderRadius: 8, paddingHorizontal: 9, paddingVertical: 9, fontSize: 12, minHeight: 39 },
  inputDisabled: { opacity: 0.55 },
  segment: { flexDirection: "row", alignItems: "center", gap: 8, flexWrap: "wrap" },
  segmentButton: { borderWidth: 1, borderColor: COLORS.border, borderRadius: 8, paddingHorizontal: 12, paddingVertical: 7 },
  segmentButtonActive: { borderColor: COLORS.yellow, backgroundColor: "#2B2412" },
  segmentText: { color: COLORS.muted, fontSize: 10, fontWeight: "700" },
  segmentTextActive: { color: COLORS.yellow },
  actions: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  button: { backgroundColor: COLORS.yellow, borderRadius: 8, paddingHorizontal: 13, paddingVertical: 10, alignItems: "center", justifyContent: "center" },
  buttonSecondary: { backgroundColor: COLORS.raised, borderWidth: 1, borderColor: COLORS.border },
  buttonText: { color: "#111111", fontSize: 11, fontWeight: "700" },
  buttonTextSecondary: { color: COLORS.text },
  disabled: { opacity: 0.4 },
  inlineSpinner: { alignSelf: "flex-start" },
  status: { color: COLORS.yellow, fontSize: 11, lineHeight: 16 },
  metrics: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  metric: { width: "48%", backgroundColor: COLORS.raised, borderRadius: 9, padding: 10, gap: 5 },
  metricLabel: { color: COLORS.muted, fontSize: 9 },
  metricValue: { color: COLORS.text, fontSize: 13, fontWeight: "700" },
  accountIdentity: { color: COLORS.muted, fontSize: 10 },
  costSchedule: { backgroundColor: COLORS.raised, borderRadius: 9, padding: 10, gap: 7 },
  costRow: { gap: 2, borderTopWidth: 1, borderTopColor: COLORS.border, paddingTop: 6 },
  costLabel: { color: COLORS.text, fontSize: 10, fontWeight: "700" },
  costValue: { color: COLORS.muted, fontSize: 9, lineHeight: 14 },
  empty: { color: COLORS.muted, fontSize: 11, lineHeight: 17 },
  rowCard: { backgroundColor: COLORS.raised, borderRadius: 9, padding: 10, flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 },
  rowCopy: { flex: 1, gap: 4 },
  rowTitle: { color: COLORS.text, fontSize: 11, fontWeight: "700" },
  rowSub: { color: COLORS.muted, fontSize: 9, lineHeight: 14 },
  orderStatus: { color: COLORS.yellow, fontSize: 9, fontWeight: "700", maxWidth: 100, textAlign: "right" },
  muted: { color: COLORS.muted, fontSize: 11 },
});
