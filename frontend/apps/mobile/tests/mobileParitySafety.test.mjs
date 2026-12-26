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

test("wallet parity build cannot initiate deposits or withdrawals", () => {
  const source = read("src/screens/WalletScreen.tsx");
  assert.doesNotMatch(source, /depositQoinWallet|withdrawQoinWallet|createQoinPaymentIdempotencyKey/);
  assert.match(source, /Payment actions are disabled in this mock\/demo parity build/);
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

test("backtests use provider-backed simulated sessions, not the retired generic replay endpoint", () => {
  const source = read("src/screens/ArchiveExploreScreen.tsx");
  assert.match(source, /startQoinBacktestSession/);
  assert.match(source, /cancelQoinBacktestSession/);
  assert.match(source, /getQoinBacktestSession/);
  assert.doesNotMatch(source, /runQoinStatePacedBacktest/);
});

test("Android package identity matches the Firebase application identity", () => {
  const config = JSON.parse(readFileSync(resolve(root, "app.json"), "utf8"));
  assert.equal(config.expo.android.package, "com.tech.funzy");
});

test("backtest diagnostics and replay use existing owner-scoped API contracts", () => {
  const source = read("src/screens/ArchiveExploreScreen.tsx");
  assert.match(source, /getQoinBacktestRunSummary/);
  assert.match(source, /getQoinBacktestEquity/);
  assert.match(source, /getQoinBacktestTrades/);
  assert.match(source, /getQoinBacktestDecisions/);
  assert.match(source, /\.points/);
  assert.match(source, /\.trades/);
  assert.match(source, /\.decisions/);
  assert.match(source, /startQoinBacktestWalkForward/);
  assert.match(source, /runQoinBacktestFeeSweep/);
  assert.match(source, /holdout_start_ms/);
  assert.match(source, /live promotion/);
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

test("walk-forward and fee sweep preserve the full request range and a separate holdout boundary", () => {
  const source = read("src/screens/ArchiveExploreScreen.tsx");
  assert.match(source, /from_ms: startMs, to_ms: endMs/);
  assert.match(source, /config: \{ from_ms: startMs, to_ms: endMs/);
  assert.match(source, /holdout_start_ms: holdoutStart/);
  assert.match(source, /to_ms: endMs/);
});

test("live session start and resume remain disabled in the mock/demo parity branch", () => {
  const source = read("src/screens/SettingsScreen.tsx");
  assert.doesNotMatch(source, /startQoinTradingSession/);
  assert.match(source, /Live start disabled in mock\/demo build/);
  assert.match(source, /Resume disabled/);
  assert.match(source, /sendSessionCommand\("stop"\)/);
});

test("no native mobile screen can submit a real broker order in the demo parity build", () => {
  const ticket = read("src/components/OrderTicket.tsx");
  const mechanics = read("src/components/MobileMechanicsScreen.tsx");
  const dashboard = read("src/screens/DashboardScreen.tsx");
  assert.doesNotMatch(ticket, /submitQoinOrder|reconcileQoinOrder|getQoinBrokerQuote/);
  assert.doesNotMatch(mechanics, /OrderTicket|submitQoinOrder/);
  assert.doesNotMatch(dashboard, /OrderTicket|submitQoinOrder/);
  assert.match(ticket, /LIVE EXECUTION DISABLED/);
});

test("persisted backtest decisions open native historical Mechanics without inventing replay frames", () => {
  const archive = read("src/screens/ArchiveExploreScreen.tsx");
  const mechanics = read("src/components/MobileMechanicsScreen.tsx");
  assert.match(archive, /getQoinBacktestDecision/);
  assert.match(archive, /onOpenDecision=\{/);
  assert.match(archive, /historicalReplay symbol=\{selected\.engineSymbol\}/);
  assert.match(mechanics, /Snapshot only · no stored frame stream/);
  assert.match(mechanics, /visibleDecision\?\.window_end_ms/);
});

test("native chart matches live TradingView and historical event-chart modes", () => {
  const mechanics = read("src/components/MobileMechanicsScreen.tsx");
  const chart = read("src/components/TradingViewChart.tsx");
  assert.match(mechanics, /<TradingViewChart symbol=\{symbol\} market=\{chartMarket \?\? mode\} \/>/);
  assert.match(mechanics, /historicalReplay \? chartHistory/);
  assert.match(chart, /tradingview\.com\/widgetembed/);
  assert.match(chart, /originWhitelist/);
  const config = JSON.parse(readFileSync(resolve(root, "package.json"), "utf8"));
  assert.equal(config.dependencies["react-native-webview"], "13.8.6");
});
