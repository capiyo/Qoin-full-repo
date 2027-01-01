import React, { useCallback, useEffect, useState } from "react";
import { View, ScrollView, Pressable, StyleSheet, TextInput } from "react-native";
import { Text } from "../components/Typography";
import { SafeAreaView } from "react-native-safe-area-context";
import { colors } from "../theme";
import { DASHBOARD_WATCHLIST, useMarketFeed } from "../useMarketFeed";
import { StatusBadge } from "../components/StatusBadge";
import { CandleChart } from "../components/CandleChart";
import { FeedBanner } from "../components/FeedBanner";
import { MarketCoveragePanel } from "../components/MarketCoveragePanel";
import { getQoinCostScheduleRows, getQoinPokeSession, getQoinPokeSessionHistory, getQoinPokeConfig, saveQoinPokeConfig, startQoinPoke, pauseQoinPoke, resumeQoinPoke, stopQoinPoke, startQoinScanner, type QoinPokeSessionSnapshot } from "@qoin/core";

function fmt(n: number) {
  return n.toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 });
}

export function DashboardScreen() {
  const { status, candlesBySymbol, quotes } = useMarketFeed();
  const [poke, setPoke] = useState<QoinPokeSessionSnapshot | null>(null);
  const [pokeHistory, setPokeHistory] = useState<{ decisions: Record<string, unknown>[]; trades: Record<string, unknown>[] } | null>(null);
  const [pokeBusy, setPokeBusy] = useState(false);
  const [pokeMessage, setPokeMessage] = useState("");
  const [pokeSymbol, setPokeSymbol] = useState("");
  const [pokeVenue, setPokeVenue] = useState("");
  const [pokeCapital, setPokeCapital] = useState("");
  const [pokeNotional, setPokeNotional] = useState("");
  const [pokeFee, setPokeFee] = useState("");
  const [pokeSlippage, setPokeSlippage] = useState("");
  const [pokeStopLoss, setPokeStopLoss] = useState("");
  const [pokeTakeProfit, setPokeTakeProfit] = useState("");
  const [pokeTrailingStop, setPokeTrailingStop] = useState("");
  const refreshPoke = useCallback(async () => {
    try {
      const [snapshot, history] = await Promise.all([getQoinPokeSession(), getQoinPokeSessionHistory({ limit: 5 })]);
      setPoke(snapshot);
      setPokeHistory(history);
      setPokeMessage("");
    } catch (error) {
      setPoke(null);
      setPokeMessage(error instanceof Error ? error.message : "Poke status unavailable. Sign in to use Poke.");
    }
  }, []);
  useEffect(() => {
    let active = true;
    getQoinPokeConfig().then(config => {
      if (!active) return;
      const account = config.config.paper_accounts[0];
      if (account) {
        setPokeSymbol(account.symbol);
        setPokeVenue(account.venue);
        setPokeCapital(String(account.initial_cash));
        setPokeNotional(String(account.notional_per_trade));
        setPokeFee(String(account.fee_bps));
        setPokeSlippage(String(account.slippage_bps));
        setPokeStopLoss(account.stop_loss_bps == null ? "" : String(account.stop_loss_bps));
        setPokeTakeProfit(account.take_profit_bps == null ? "" : String(account.take_profit_bps));
        setPokeTrailingStop(account.trailing_stop_bps == null ? "" : String(account.trailing_stop_bps));
      }
    }).catch(() => undefined);
    void refreshPoke();
    const timer = setInterval(() => void refreshPoke(), 5000);
    return () => { active = false; clearInterval(timer); };
  }, [refreshPoke]);
  const savePokeConfiguration = async () => {
    const initialCash = Number(pokeCapital);
    const notional = Number(pokeNotional);
    const fee = Number(pokeFee);
    const slippage = Number(pokeSlippage);
    if (!pokeSymbol.trim() || !pokeVenue.trim() ||
        !Number.isFinite(initialCash) || !Number.isFinite(notional) || !Number.isFinite(fee) || !Number.isFinite(slippage) ||
        initialCash <= 0 || notional <= 0 || notional > initialCash || fee < 0 || fee > 100 || slippage < 0 || slippage > 100 ||
        [pokeStopLoss,pokeTakeProfit,pokeTrailingStop].some(value => value.trim() !== "" && (!Number.isFinite(Number(value)) || Number(value) <= 0 || Number(value) > 10_000))) {
      setPokeMessage("Enter a valid instrument, venue, currency, capital and notional.");
      return;
    }
    setPokeBusy(true);
    setPokeMessage("");
    try {
      await saveQoinPokeConfig({
        minimum_observations: 30,
        minimum_signal_evaluations: 8,
        session_minutes: 0,
        mode: "paper",
        paper_accounts: [{
          symbol: pokeSymbol.trim().toUpperCase(),
          venue: pokeVenue.trim().toLowerCase(),
          quote_currency: "",
          initial_cash: initialCash,
          notional_per_trade: notional,
          contract_multiplier: 0,
          quantity_step: 0,
          reinvest_profits: true,
          fee_bps: fee,
          slippage_bps: slippage,
          stop_loss_bps: pokeStopLoss.trim() ? Number(pokeStopLoss) : null,
          take_profit_bps: pokeTakeProfit.trim() ? Number(pokeTakeProfit) : null,
          trailing_stop_bps: pokeTrailingStop.trim() ? Number(pokeTrailingStop) : null,
        }],
      });
      await refreshPoke();
      const confirmedConfig = await getQoinPokeConfig();
      const saved = confirmedConfig.config.paper_accounts[0];
      if (!saved || saved.symbol !== pokeSymbol.trim().toUpperCase() || saved.venue !== pokeVenue.trim().toLowerCase()
          || saved.initial_cash !== initialCash || saved.notional_per_trade !== notional
          || saved.fee_bps !== fee || saved.slippage_bps !== slippage) {
        throw new Error("Poke configuration was accepted, but the authoritative owner configuration could not be confirmed.");
      }
      setPokeMessage("Poke configuration saved and confirmed by the backend. Session runs continuously until stopped.");
    } catch (error) {
      setPokeMessage(error instanceof Error ? error.message : "Poke configuration could not be saved.");
    } finally {
      setPokeBusy(false);
    }
  };
  const actOnPoke = async (action: "start" | "pause" | "resume" | "stop") => {
    setPokeBusy(true);
    setPokeMessage("");
    try {
      if (action === "start") {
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
      await refreshPoke();
      const confirmed = await getQoinPokeSession();
      const ok = action === "start" || action === "resume"
        ? confirmed.active && !confirmed.paused
        : action === "pause" ? confirmed.paused
        : !confirmed.active && !confirmed.paused;
      if (!ok) throw new Error("Poke request was accepted, but the authoritative backend snapshot does not confirm the requested state.");
      setPoke(confirmed);
    } catch (error) {
      setPokeMessage(error instanceof Error ? error.message : "Poke action could not be completed.");
      await refreshPoke();
    } finally {
      setPokeBusy(false);
    }
  };
  const [active, setActive] = useState<string>(DASHBOARD_WATCHLIST[0]);
  const q = quotes[active];
  const up = q.changePct24h >= 0;
  const market = ["EUR/USD", "GBP/USD", "USD/JPY", "AUD/USD"].includes(active)
    ? "FOREX" : ["XAU/USD", "WTI"].includes(active) ? "COMMODITY"
      : ["AAPL", "MSFT", "NVDA", "AMZN"].includes(active) ? "EQUITY"
        : ["SPX500", "NAS100"].includes(active) ? "INDEX" : "CRYPTO";
  const quoteCurrency = active === "USD/JPY" ? "JPY" : "USD";
  const currencyMark = quoteCurrency === "JPY" ? "¥" : "$";

  return (
    <SafeAreaView style={styles.screen}>
      <View style={styles.header}>
        <Text style={styles.title}>Dashboard</Text>
        <StatusBadge status={status} />
      </View>

      <FeedBanner status={status} />

      <ScrollView horizontal showsHorizontalScrollIndicator={false} style={styles.watchlist}>
        {DASHBOARD_WATCHLIST.map((symbol) => {
          const qt = quotes[symbol];
          const itemUp = qt.changePct24h >= 0;
          const isActive = symbol === active;
          return (
            <Pressable
              key={symbol}
              onPress={() => setActive(symbol)}
              style={[styles.chip, isActive && styles.chipActive]}
            >
              <Text style={styles.chipSymbol}>{symbol}</Text>
              <Text style={[styles.chipPct, { color: itemUp ? colors.bullish : colors.bearish }]}>
                {itemUp ? "+" : ""}
                {qt.changePct24h.toFixed(2)}%
              </Text>
            </Pressable>
          );
        })}
      </ScrollView>

      <ScrollView showsVerticalScrollIndicator={false}>
        <MarketCoveragePanel />
        <View style={styles.pokeCard}>
          <View style={styles.pokeHeading}>
            <Text style={styles.pokeTitle}>Poke</Text>
            <Text style={styles.pokeStatus}>{poke?.paused ? "PAUSED" : poke?.active ? "RUNNING" : "STOPPED"}</Text>
          </View>
          <Text style={styles.pokeDescription}>
            {poke?.accounts?.length ?? 0} simulated instrument accounts · server-side session · real orders disabled
          </Text>
          <Text style={styles.pokeDescription}>Quote currency, contract multiplier, quantity increment and activity units are resolved from validated provider metadata. Missing metadata blocks execution.</Text>
          <View style={styles.pokeConfig}>
            <TextInput accessibilityLabel="Poke instrument" value={pokeSymbol} onChangeText={setPokeSymbol} autoCapitalize="characters" placeholder="Instrument (BTCUSDT)" placeholderTextColor={colors.textMuted} style={styles.pokeInput} editable={!poke?.active && !poke?.paused} />
            <TextInput accessibilityLabel="Poke venue" value={pokeVenue} onChangeText={setPokeVenue} autoCapitalize="none" placeholder="Venue ID" placeholderTextColor={colors.textMuted} style={styles.pokeInput} editable={!poke?.active && !poke?.paused} />
            <View style={styles.pokeConfigRow}>
              <TextInput accessibilityLabel="Poke starting capital" value={pokeCapital} onChangeText={setPokeCapital} keyboardType="decimal-pad" placeholder="Capital" placeholderTextColor={colors.textMuted} style={[styles.pokeInput, styles.pokeInputHalf]} editable={!poke?.active && !poke?.paused} />
              <TextInput accessibilityLabel="Poke entry notional" value={pokeNotional} onChangeText={setPokeNotional} keyboardType="decimal-pad" placeholder="Notional" placeholderTextColor={colors.textMuted} style={[styles.pokeInput, styles.pokeInputHalf]} editable={!poke?.active && !poke?.paused} />
              <TextInput accessibilityLabel="Poke fee basis points" value={pokeFee} onChangeText={setPokeFee} keyboardType="decimal-pad" placeholder="Fee bps (required)" placeholderTextColor={colors.textMuted} style={[styles.pokeInput, styles.pokeInputHalf]} editable={!poke?.active && !poke?.paused} />
              <TextInput accessibilityLabel="Poke slippage basis points" value={pokeSlippage} onChangeText={setPokeSlippage} keyboardType="decimal-pad" placeholder="Slippage bps (required)" placeholderTextColor={colors.textMuted} style={[styles.pokeInput, styles.pokeInputHalf]} editable={!poke?.active && !poke?.paused} />
              <TextInput accessibilityLabel="Poke stop loss basis points" value={pokeStopLoss} onChangeText={setPokeStopLoss} keyboardType="decimal-pad" placeholder="Stop loss bps" placeholderTextColor={colors.textMuted} style={[styles.pokeInput, styles.pokeInputHalf]} editable={!poke?.active && !poke?.paused} />
              <TextInput accessibilityLabel="Poke take profit basis points" value={pokeTakeProfit} onChangeText={setPokeTakeProfit} keyboardType="decimal-pad" placeholder="Take profit bps" placeholderTextColor={colors.textMuted} style={[styles.pokeInput, styles.pokeInputHalf]} editable={!poke?.active && !poke?.paused} />
              <TextInput accessibilityLabel="Poke trailing stop basis points" value={pokeTrailingStop} onChangeText={setPokeTrailingStop} keyboardType="decimal-pad" placeholder="Trailing bps" placeholderTextColor={colors.textMuted} style={[styles.pokeInput, styles.pokeInputHalf]} editable={!poke?.active && !poke?.paused} />
            </View>
            {!poke?.active && !poke?.paused ? <Pressable disabled={pokeBusy} onPress={() => void savePokeConfiguration()} style={styles.pokeButtonSecondary}><Text style={styles.pokeButtonText}>Save configuration</Text></Pressable> : null}
          </View>
          {pokeMessage ? <Text style={styles.pokeError}>{pokeMessage}</Text> : null}
          {poke?.accounts?.map(account => (
            <View key={account.venue + ":" + account.symbol} style={styles.pokeAccount}>
              <View style={styles.pokeAccountHeading}><Text style={styles.pokeAccountName}>{account.symbol} · {account.venue}</Text><Text style={styles.pokeAccountEquity}>{account.quote_currency} {account.equity.toFixed(2)}</Text></View>
              <Text style={styles.pokeDescription}>Cash {account.cash.toFixed(2)} · Realized {account.realized_pnl.toFixed(2)} · Unrealized {account.unrealized_pnl.toFixed(2)} · Fees {account.fees_paid.toFixed(2)}</Text>
              <Text style={styles.pokeDescription}>Funding paid / received {account.funding_paid.toFixed(2)} · Funding status {account.cost_schedule?.funding?.source ?? account.cost_schedule?.funding?.availability ?? "unavailable"}</Text>
              <Text style={styles.pokeDescription}>{account.entries} entries / {account.exits} exits · {account.win_rate_pct.toFixed(1)}% win rate · {account.has_open_position ? "position open" : "flat"}</Text>
              <Text style={styles.pokeDescription}>Adaptive edge {account.adaptive_edge_status ?? "warming up"} · {String(account.latest_adaptive_decision?.action ?? "neutral").toUpperCase()} · {Number(account.latest_adaptive_decision?.directional_outcomes_matured ?? 0)} matured outcomes</Text>
              <Text style={styles.pokeDescription}>Last simulated order {account.latest_order ? `${account.latest_order.side.toUpperCase()} · ${account.latest_order.status.replace(/_/g, " ")} · filled ${account.latest_order.filled_quantity ?? 0} / remaining ${account.latest_order.remaining_quantity ?? 0}` : "—"}</Text>
              {account.order_history?.slice(-4).reverse().map((order) => <Text key={order.order_id} style={styles.pokeDescription}>{order.side.toUpperCase()} · {order.status.replace(/_/g, " ")} · {Number(order.filled_quantity ?? 0).toPrecision(4)} / {Number(order.requested_quantity ?? 0).toPrecision(4)}</Text>)}
              {account.open_position ? <Text style={styles.pokeDescription}>Stops · SL {typeof account.open_position.stop_loss_price === "number" ? account.open_position.stop_loss_price.toFixed(6) : "off"} · TP {typeof account.open_position.take_profit_price === "number" ? account.open_position.take_profit_price.toFixed(6) : "off"} · Trail {typeof account.open_position.trailing_stop_price === "number" ? account.open_position.trailing_stop_price.toFixed(6) : "off"}</Text> : null}
            </View>
          ))}
          <View style={styles.pokeHistory}>
            <Text style={styles.pokeDescription}>Recent decisions: {pokeHistory?.decisions?.length ?? 0} · completed simulated trades: {pokeHistory?.trades?.length ?? 0}</Text>
            {pokeHistory?.trades?.slice(0,3).map((trade,index) => <Text key={String(trade.exit_event_id ?? index)} style={styles.pokeDescription}>{String(trade.symbol ?? "Instrument")} · {String(trade.exit_reason ?? "exit")} · {typeof trade.net_pnl === "number" ? trade.net_pnl.toFixed(2) : "—"}</Text>)}
          </View>
          <View style={styles.pokeActions}>
            {!poke?.active && !poke?.paused ? (
              <Pressable disabled={pokeBusy} onPress={() => void actOnPoke("start")} style={styles.pokeButton}><Text style={styles.pokeButtonText}>Start</Text></Pressable>
            ) : null}
            {poke?.active ? (
              <Pressable disabled={pokeBusy} onPress={() => void actOnPoke("pause")} style={styles.pokeButton}><Text style={styles.pokeButtonText}>Pause</Text></Pressable>
            ) : null}
            {poke?.paused ? (
              <Pressable disabled={pokeBusy} onPress={() => void actOnPoke("resume")} style={styles.pokeButton}><Text style={styles.pokeButtonText}>Resume</Text></Pressable>
            ) : null}
            {poke?.active || poke?.paused ? (
              <Pressable disabled={pokeBusy} onPress={() => void actOnPoke("stop")} style={styles.pokeButtonSecondary}><Text style={styles.pokeButtonText}>Stop</Text></Pressable>
            ) : null}
          </View>
        </View>
        <View style={styles.card}>
          <View style={styles.instrumentHeading}>
            <Text style={styles.symbol}>{active}</Text>
            <Text style={styles.marketTag}>{market}</Text>
          </View>
          <Text style={styles.price}>{q.price > 0 ? currencyMark + fmt(q.price) : "—"}</Text>
          <Text style={{ color: up ? colors.bullish : colors.bearish, fontWeight: "600", marginBottom: 8 }}>
            {q.price > 0 ? (up ? "+" : "") + q.changePct24h.toFixed(2) + "% (observed window)" : "Waiting for live provider data"}
          </Text>
          <CandleChart candles={candlesBySymbol[active]} width={320} height={200} />
        </View>
        <View style={styles.executionNote}>
          <Text style={styles.executionNoteTitle}>LIVE EXECUTION DISABLED</Text>
          <Text style={styles.executionNoteText}>This mobile parity build is research-only. Broker order submission is disabled; no real orders are sent from the dashboard.</Text>
        </View>
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: colors.bgPrimary, padding: 16 },
  header: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", marginBottom: 12 },
  title: { color: colors.textPrimary, fontSize: 20, fontWeight: "700" },
  watchlist: { flexGrow: 0, marginBottom: 12 },
  chip: { backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 0, padding: 10, marginRight: 8, minWidth: 100 },
  chipActive: { backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent" },
  chipSymbol: { color: colors.textPrimary, fontSize: 12, fontWeight: "600" },
  chipPct: { fontSize: 12, marginTop: 2, fontWeight: "600" },
  card: { backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 0, padding: 16 },
  instrumentHeading: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  symbol: { color: colors.textMuted, fontSize: 13, fontWeight: "600" },
  marketTag: { color: colors.textMuted, fontSize: 9, fontWeight: "700", letterSpacing: .6 },
  price: { color: colors.textPrimary, fontSize: 28, fontWeight: "700" },
  pokeCard: { marginTop: 12, padding: 14, borderRadius: 12, borderWidth: 1, borderColor: colors.border, backgroundColor: colors.bgSecondary },
  pokeHeading: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  pokeTitle: { color: colors.textPrimary, fontSize: 16, fontWeight: "700" },
  pokeStatus: { color: colors.accent, fontSize: 10, fontWeight: "700", letterSpacing: 0.8 },
  pokeDescription: { color: colors.textMuted, fontSize: 11, marginTop: 6, lineHeight: 16 },
  pokeError: { color: colors.bearish, fontSize: 11, marginTop: 8 },
  pokeConfig: { marginTop: 12, gap: 8 },
  pokeConfigRow: { flexDirection: "row", gap: 6 },
  pokeInput: { color: colors.textPrimary, borderWidth: 1, borderColor: colors.border, borderRadius: 8, paddingHorizontal: 10, paddingVertical: 8, fontSize: 12 },
  pokeInputHalf: { flex: 1, minWidth: 0 },
  pokeAccount: { marginTop: 10, paddingTop: 10, borderTopWidth: 1, borderTopColor: colors.border },
  pokeAccountHeading: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", gap: 8 },
  pokeAccountName: { color: colors.textPrimary, fontSize: 11, fontWeight: "700" },
  pokeAccountEquity: { color: colors.accent, fontSize: 12, fontWeight: "700" },
  pokeHistory: { marginTop: 8, gap: 4 },
  pokeActions: { flexDirection: "row", gap: 8, marginTop: 12 },
  pokeButton: { backgroundColor: colors.accent, paddingHorizontal: 16, paddingVertical: 9, borderRadius: 8 },
  pokeButtonSecondary: { borderWidth: 1, borderColor: colors.border, paddingHorizontal: 16, paddingVertical: 9, borderRadius: 8 },
  pokeButtonText: { color: colors.bgPrimary, fontSize: 12, fontWeight: "700" },
  executionNote: { marginTop: 12, padding: 12, borderRadius: 0, backgroundColor: "transparent" },
  executionNoteTitle: { color: colors.textPrimary, fontSize: 11, fontWeight: "700" },
  executionNoteText: { color: colors.textMuted, fontSize: 10, lineHeight: 15, marginTop: 4 },
});
