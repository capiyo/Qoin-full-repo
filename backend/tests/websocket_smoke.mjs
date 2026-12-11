const assert = (condition, message) => {
  if (!condition) throw new Error(message);
};

const derivativeGate = await fetch("http://127.0.0.1:8080/api/v1/derivatives/price", {
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify({
    instrument_type: "option", kind: "call", spot: 100, strike: 100,
    time_years: 1, risk_free_rate: 0.05, dividend_yield: 0,
    volatility: 0.2, multiplier: 1
  })
});
assert(
  derivativeGate.status === 401 || derivativeGate.status === 503,
  `Derivatives gateway route must be reachable and fail closed without identity: HTTP ${derivativeGate.status} ${await derivativeGate.text()}`
);

const eventId = `websocket-smoke-${Date.now()}`;
const socket = new WebSocket("ws://127.0.0.1:8080/api/v1/stream?symbols=WS_SMOKE");
const timeout = setTimeout(() => {
  socket.close();
  process.exitCode = 1;
  console.error("Timed out waiting for the market.update event through the Drogon WebSocket proxy");
}, 15000);

let injected = false;
socket.addEventListener("open", async () => {
  if (injected) return;
  injected = true;
  try {
    const response = await fetch("http://127.0.0.1:8081/internal/events", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        // Match the disposable token configured by the Axum-Drogon integration fixture.
        "x-qoin-ledger-maintenance-token": process.env.QOIN_LEDGER_MAINTENANCE_TOKEN || "ci-ledger-maintenance-token-for-tests"
      },
      body: JSON.stringify({
        event_id: eventId,
        venue: "ci_ws",
        symbol: "WS_SMOKE",
        event_type: "trade",
        ts_ms: Date.now(),
        price: 100.25,
        size: 2,
        side: "buy"
      })
    });
    assert(response.ok, `Internal market ingestion failed: HTTP ${response.status} ${await response.text()}`);
  } catch (error) {
    clearTimeout(timeout);
    socket.close();
    console.error(error);
    process.exitCode = 1;
  }
});

socket.addEventListener("message", (message) => {
  let update;
  try {
    update = JSON.parse(String(message.data));
  } catch {
    return;
  }
  if (update.type !== "market.update" || update.event?.event_id !== eventId) return;
  try {
    assert(update.symbol === "WS_SMOKE", "Stream symbol did not match the subscribed instrument");
    assert(update.state?.symbol === "WS_SMOKE", "Stream omitted the persisted market state");
    assert(update.decision && typeof update.decision === "object", "Stream omitted the state-paced decision mechanics");
    assert(update.checkpoint_persisted === true, "First event did not create the initial compact session checkpoint");
    assert(update.decision.state_paced_authoritative === true, "Stream decision was not marked state-paced authoritative");
    assert(update.decision.model_version === "qoin-state-paced-v1", "Stream decision reported the wrong authoritative model version");
    assert(update.decision.research_only === false, "The live state-paced decision was incorrectly marked research-only");
    assert(update.decision.execution_authorized === false && update.decision.orders_authorized === false, "A streamed decision must never authorize execution or orders");
    assert(Object.prototype.hasOwnProperty.call(update, "market_vector"), "Stream omitted the shared input market-vector result");
    assert(update.v2_relationship_discovery?.status === "explicit_request_required", "Stream omitted the explicit V2 discovery boundary");
    assert(update.v2_relationship_discovery?.decision_authority === "state_paced_live", "V2 stream telemetry must preserve state-paced live decision authority");
    assert(update.v2_relationship_discovery?.v1_signal_role === "input_component_only", "The V1 signal must remain an input component, not an independent decision authority");
    assert(update.v2_relationship_discovery?.orders_authorized === false, "V2 discovery telemetry must never authorize orders");
    clearTimeout(timeout);
    socket.close();
    console.log("WebSocket smoke passed: gateway proxy delivered the source event, state-paced authoritative decision, input vector and non-executable V2 discovery telemetry.");
  } catch (error) {
    clearTimeout(timeout);
    socket.close();
    console.error(error);
    process.exitCode = 1;
  }
});

socket.addEventListener("error", () => {
  clearTimeout(timeout);
  console.error("WebSocket connection failed");
  process.exitCode = 1;
});
