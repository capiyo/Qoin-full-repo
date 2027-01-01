import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const read = path => readFileSync(resolve(root, path), "utf8");

test("scanner controls use scanner endpoints and never start a trading session", () => {
  const source = read("src/screens/ArchiveExploreScreen.tsx");
  assert.match(source, /await startQoinScanner\(\)/);
  assert.match(source, /await stopQoinScanner\(\)/);
  assert.doesNotMatch(source, /startQoinTradingSession|commandQoinTradingSession/);
});

test("wallet renders authenticated backend balance and transaction history", () => {
  const source = read("src/screens/WalletScreen.tsx");
  assert.match(source, /getQoinWalletBalance\(\)/);
  assert.match(source, /getQoinPaymentHistory\(\)/);
  assert.match(source, /manual_reconciliation_required/);
  assert.match(source, /status === "unknown"/);
  assert.doesNotMatch(source, /mockWallet|DEMO_BALANCE|sampleTransactions/);
});

test("positions are loaded from broker-confirmed account inventory, not synthetic fixtures", () => {
  const source = read("src/screens/PositionsScreen.tsx");
  assert.match(source, /getQoinBrokerAccounts/);
  assert.match(source, /getQoinBrokerPositions/);
  assert.doesNotMatch(read("src/useMarketFeed.ts"), /mockPositions/);
});

test("archive does not fabricate demo instruments, profile activity or social counters", () => {
  const source = read("src/screens/ArchiveExploreScreen.tsx");
  assert.doesNotMatch(source, /MOBILE_DEMO_ARCHIVE|DEMO_PROFILE|DEMO_MECHANICS_CHATS|qoin:explore-social:v1|toggleCardLike|submitCardComment/);
  assert.match(source, /Discussion is unavailable/);
});

test("instrument cards use their own durable Poke lifecycle, not the global supervisor", () => {
  const source = read("src/screens/ArchiveExploreScreen.tsx");
  assert.match(source, /getQoinInstrumentPoke/);
  assert.match(source, /startQoinInstrumentPoke/);
  assert.match(source, /pauseQoinInstrumentPoke/);
  assert.match(source, /resumeQoinInstrumentPoke/);
  assert.match(source, /stopQoinInstrumentPoke/);
  assert.match(source, /cardPokeKey/);
  assert.doesNotMatch(source, /runQoinStatePacedBacktest/);
});

test("Android package identity matches the Firebase application identity", () => {
  const config = JSON.parse(readFileSync(resolve(root, "app.json"), "utf8"));
  assert.equal(config.expo.android.package, "com.tech.funzy");
});

test("global Poke uses persisted simulated session, trade history and configurable costs", () => {
  const source = read("src/components/PokeScreen.tsx");
  assert.match(source, /getQoinPokeSession\(\)/);
  assert.match(source, /getQoinPokeSessionHistory/);
  assert.match(source, /startQoinPoke/);
  assert.match(source, /pauseQoinPoke/);
  assert.match(source, /resumeQoinPoke/);
  assert.match(source, /stopQoinPoke/);
  assert.match(source, /fee_bps/);
  assert.match(source, /slippage_bps/);
  assert.match(source, /execution_latency_ms/);
});

test("scanner long-press exposes global coverage and per-instrument freshness diagnostics", () => {
  const source = read("src/screens/ArchiveExploreScreen.tsx");
  assert.match(source, /onLongPress=\{\(\) => setScannerDetailsOpen\(true\)\}/);
  assert.match(source, /<MarketCoveragePanel \/>/);
  assert.match(source, /getQoinMarketDataCoverage/);
  assert.match(source, /getQoinMarketProviderHealth/);
  assert.match(source, /Scanner controls only start or stop the scanner service/);
});

test("positions respect explicit portfolio-reporting purpose selection", () => {
  const source = read("src/screens/PositionsScreen.tsx");
  assert.match(source, /getQoinBrokerAccountPurposeSelections/);
  assert.match(source, /purpose === "portfolio_reporting"/);
  assert.match(source, /selectedKeys\.has/);
});

test("notification read state changes only after backend confirmation", () => {
  const source = read("src/screens/ArchiveExploreScreen.tsx");
  const start = source.indexOf("const markAllNotificationsRead");
  const end = source.indexOf("const unreadNotifications", start);
  assert.ok(start >= 0 && end > start);
  const handler = source.slice(start, end);
  assert.ok(handler.indexOf("await markQoinNotificationsRead") < handler.indexOf("setNotifications(current"));
  assert.match(handler, /catch/);
});

test("broker quick modal renders only backend catalogue results and links account setup", () => {
  const source = read("src/screens/ArchiveExploreScreen.tsx");
  assert.doesNotMatch(source, /MOBILE_BROKER_DIRECTORY/);
  assert.match(source, /getQoinBrokerCatalogue\(\)/);
  assert.match(source, /No static provider list is substituted/);
  assert.match(source, /Manage linked accounts, discovery & credentials/);
});

test("instrument Poke card state is keyed by exact venue and instrument identity", () => {
  const source = read("src/screens/ArchiveExploreScreen.tsx");
  assert.match(source, /const cardPokeKey/);
  assert.match(source, /item\.engineVenue\.toLowerCase\(\)/);
  assert.match(source, /item\.engineSymbol\.toUpperCase\(\)/);
  assert.match(source, /startQoinInstrumentPoke\(item\.engineSymbol, item\.engineVenue\)/);
  assert.match(source, /stopQoinInstrumentPoke\(item\.engineSymbol, item\.engineVenue\)/);
});

test("global and card Poke show success only after authoritative backend confirmation", () => {
  const globalPoke = read("src/components/PokeScreen.tsx");
  const cards = read("src/screens/ArchiveExploreScreen.tsx");
  assert.match(globalPoke, /getQoinPokeConfig\(\), getQoinPokeSession\(\)/);
  assert.match(globalPoke, /authoritative backend snapshot does not confirm the requested state/);
  assert.match(cards, /getQoinInstrumentPokeSessions\(\)/);
  assert.match(cards, /const confirmed = await getQoinInstrumentPoke\(item\.engineSymbol, item\.engineVenue\)/);
  assert.match(cards, /authoritative backend snapshot does not confirm the requested state/);
});

test("mobile exposes authenticated server-owned live session start and resume", () => {
  const source = read("src/screens/SettingsScreen.tsx");
  assert.match(source, /startQoinTradingSession/);
  assert.match(source, /sendSessionCommand\("resume"\)/);
  assert.match(source, /purposeSelections\.live_trading/);
  assert.match(source, /selected_instruments/);
  assert.match(source, /account_verified === true/);
  assert.match(source, /provider_account_healthy === true/);
  assert.match(source, /trading_enabled/);
  assert.match(source, /sendSessionCommand\("stop"\)/);
  assert.match(source, /sendSessionCommand\("emergency_stop"\)/);
});

test("native Mechanics replay uses persisted decision snapshots without inventing frame streams", () => {
  const mechanics = read("src/components/MobileMechanicsScreen.tsx");
  assert.match(mechanics, /historicalReplay\?: boolean/);
  assert.match(mechanics, /replayFrames\?: QoinReplayFrame\[\]/);
  assert.match(mechanics, /Snapshot only · no stored frame stream/);
  assert.match(mechanics, /visibleDecision\?\.window_end_ms/);
  assert.match(mechanics, /getQoinHistoricalCandles/);
});

test("native chart matches live TradingView and historical event-chart modes", () => {
  const mechanics = read("src/components/MobileMechanicsScreen.tsx");
  const chart = read("src/components/TradingViewChart.tsx");
  assert.match(mechanics, /<TradingViewChart symbol=\{symbol\} market=\{chartMarket \?\? mode\}\/\>/);
  assert.match(mechanics, /historicalReplay \? chartHistory/);
  assert.match(chart, /tradingview\.com\/widgetembed/);
  assert.match(chart, /originWhitelist/);
  const config = JSON.parse(readFileSync(resolve(root, "package.json"), "utf8"));
  assert.equal(config.dependencies["react-native-webview"], "13.8.6");
});
