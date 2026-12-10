import { DEMO_MECHANICS_CHATS, DEMO_PROFILE, DEMO_CONTENT_NOTICE } from "@qoin/core";
import React, { useEffect, useMemo, useRef, useState } from "react";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { Alert } from "react-native";
import { Modal, Pressable, ScrollView, StyleSheet, Text as NativeText, type TextProps, TextInput as NativeTextInput, type TextInputProps, useWindowDimensions, View } from "react-native";
import Svg, { Circle, Line, Polygon, Polyline, Rect, Text as SvgText } from "react-native-svg";
import MobileMechanicsScreen from "../components/MobileMechanicsScreen";
import { SafeAreaView } from "react-native-safe-area-context";
import { subscribeQoinAuth, signOutQoinUser, getQoinArchivedSymbols, saveQoinArchivedSymbols, getQoinBrokerSelections, saveQoinBrokerSelections, getQoinBrokerReadiness, getQoinNotifications, getQoinNotificationPreferences, updateQoinNotificationPreferences, recordQoinNotification, markQoinNotificationsRead, getQoinAlgorithmDecision, getInstrumentVector, getQoinAlgorithmSelections, saveQoinAlgorithmSelection, getQoinMarketState, getInstrumentVectorHistory, getQoinEvents, getQoinSetLedger, getQoinCalendar, getQoinInstruments, getQoinStocksInstruments, getQoinNews, getQoinStrategy, getQoinAlgorithmCatalogue, getQoinBrokerCatalogue, runQoinBacktest, runQoinStatePacedBacktest, getQoinInvestmentPlan, saveQoinInvestmentPlan, getQoinOperatingCycle, configureQoinOperatingCycle, startQoinOperatingCycle, stopQoinOperatingCycle, getQoinPaperSession, type QoinOperatingCycleConfig, type QoinOperatingCycleSnapshot, type QoinPaperSessionSnapshot, subscribeQoinStream, QOIN_FEATURE_NAMES, type QoinAlgorithmCatalogue, type QoinBacktestResult, type QoinStatePacedBacktestResult, type QoinVectorDecision, type QoinVectorHistory, type QoinMarketState, type QoinNewsItem, type QoinInstrument, type QoinStreamUpdate, type QoinMacroEvent, type QoinMarketEvent, type QoinSetLedger, type QoinStrategy, type QoinNotificationPreferences, type QoinUser } from "@qoin/core";

type Market = QoinInstrument["asset_class"];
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
};

type Props = { mode: "Archive" | "Forex" | "Stocks" | "Derivatives"; onAuthRequested: () => void; onHeaderVisibilityChange?: (visible: boolean) => void; onNavigateTab?: (tab: "Archive" | "Forex" | "Stocks" | "Derivatives") => void };

function Text(props: TextProps) {
  const flattened = StyleSheet.flatten(props.style);
  const weight = flattened?.fontWeight;
  const fontFamily = flattened?.fontFamily ?? (weight === "700" || weight === "800" || weight === "900" || weight === "bold" ? "DMSans_700Bold" : weight === "500" || weight === "600" ? "DMSans_500Medium" : "DMSans_400Regular");
  return <NativeText {...props} style={[{ fontFamily }, props.style]} />;
}

function TextInput(props: TextInputProps) {
  return <NativeTextInput {...props} selectionColor={props.selectionColor ?? "#2563EB"} style={[{ fontFamily: "DMSans_400Regular" }, props.style]} />;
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
      {[14,24,34].map((radius) => <Polygon key={radius} points={labels.map((_,i) => { const a=-Math.PI/2+i*Math.PI*2/labels.length; return (50+Math.cos(a)*radius)+","+(50+Math.sin(a)*radius); }).join(" ")} fill="none" stroke="#DCE4EF" strokeWidth=".5" />)}
      {labels.map((label,i) => { const a=-Math.PI/2+i*Math.PI*2/labels.length; return <React.Fragment key={label}><Line x1="50" y1="50" x2={50+Math.cos(a)*35} y2={50+Math.sin(a)*35} stroke="#DCE4EF" strokeWidth=".5" /><SvgText x={50+Math.cos(a)*43} y={50+Math.sin(a)*43} fill="#7F8DA1" fontSize="4.5" textAnchor="middle">{label}</SvgText></React.Fragment>; })}
      {completeProfile ? <Polygon points={coordinates.join(" ")} fill="#2563EB" fillOpacity=".16" stroke="#2563EB" strokeWidth="1.2" /> : <SvgText x="50" y="52" fill="#7D8BA1" fontSize="5" textAnchor="middle">{decision ? "INCOMPLETE INPUTS" : "NO FEATURE VECTOR"}</SvgText>}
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


function MobileMeasureLedgerDecisionPanel({decision}:{decision:QoinVectorDecision|null}) {
  const components=Object.entries(decision?.measure_components||{});
  return <View style={styles.tracePanel}>
    <Text style={styles.attentionTitle}>V2 · Measure Theory + Ledger</Text>
    <Text style={styles.attentionCaption}>Independent empirical-measure engine. Counting and trade-size measures are distinct. Missing sizes are not imputed; temporal precedence is not a causal claim.</Text>
    <View style={styles.liveGrid}>
      {[["Decision",decision?.action?.toUpperCase()||"WAIT"],["Measure score",decision?.score?.toFixed(4)??"—"],["Observed weight",decision?.measure_weight_total?.toFixed(2)??"—"],["Event universe",String(decision?.diagnostics?.universe_count??"—")]].map(([label,value])=><View key={label} style={styles.liveMetric}><Text style={styles.engineLabel}>{label}</Text><Text style={styles.engineValue}>{value}</Text></View>)}
    </View>
    {components.map(([name,item])=><View key={name} style={styles.strategyWeightRow}><Text style={styles.metricLabel}>{name.replaceAll("_"," ")}</Text><View style={styles.strategyWeightValues}><Text style={styles.attentionCaption}>Measure {item.value.toFixed(4)}</Text><Text style={styles.attentionCaption}>Weight {item.weight.toFixed(2)} · contribution {item.weighted_value.toFixed(4)}</Text></View></View>)}
    <Text style={styles.disclaimer}>{decision?.reason||"Waiting for sufficient valid event evidence."}</Text>
    {decision?.diagnostics?<Text selectable style={styles.traceJson}>{JSON.stringify(decision.diagnostics,null,2)}</Text>:null}
  </View>;
}

function MobileSetLedgerPanel({ ledger, status }: { ledger: QoinSetLedger | null; status: string }) {
  const firstSet = ledger?.sets[0];
  const secondSet = ledger?.sets[1];
  const firstMembers = new Set(firstSet?.member_event_ids ?? []);
  const secondMembers = new Set(secondSet?.member_event_ids ?? []);
  const intersectionCount = [...firstMembers].filter((id) => secondMembers.has(id)).length;
  const unionCount = new Set([...firstMembers, ...secondMembers]).size;
  const overlapMatrix = (ledger?.sets ?? []).map((set) => (ledger?.sets ?? []).map((other) => {
    const otherMembers = new Set(other.member_event_ids);
    const count = set.member_event_ids.filter((id) => otherMembers.has(id)).length;
    const denominator = Math.min(set.measure.counting_measure, other.measure.counting_measure);
    return { count, intensity: denominator > 0 ? count / denominator : 0 };
  }));
  return <View style={styles.tracePanel}>
    <Text style={styles.attentionTitle}>Version 2 · Set &amp; relation ledger</Text>
    <Text style={styles.attentionCaption}>Derived from persisted events · read-only · separate from V1 decisions</Text>
    <Text accessibilityLiveRegion="polite" style={styles.attentionCaption}>{status}</Text>
    {!ledger ? <Text style={styles.disclaimer}>{status}</Text> : <>
      {firstSet && secondSet ? <View style={styles.setVenn}>
        <Svg viewBox="0 0 320 150" width="100%" height={150}>
          <Circle cx="119" cy="72" r="54" fill="#2563EB" fillOpacity=".24" stroke="#2563EB" strokeWidth="1.5"/>
          <Circle cx="201" cy="72" r="54" fill="#2563EB" fillOpacity=".24" stroke="#2563EB" strokeWidth="1.5"/>
          <SvgText x="88" y="17" fill="#2563EB" fontSize="9" fontWeight="700" textAnchor="middle">{firstSet.label.slice(0,20)}</SvgText>
          <SvgText x="232" y="17" fill="#2563EB" fontSize="9" fontWeight="700" textAnchor="middle">{secondSet.label.slice(0,20)}</SvgText>
          <SvgText x="91" y="76" fill="#1D4ED8" fontSize="14" fontWeight="700" textAnchor="middle">{Math.max(0,firstSet.measure.counting_measure-intersectionCount)}</SvgText>
          <SvgText x="160" y="76" fill="#1D4ED8" fontSize="14" fontWeight="700" textAnchor="middle">{intersectionCount}</SvgText>
          <SvgText x="229" y="76" fill="#1D4ED8" fontSize="14" fontWeight="700" textAnchor="middle">{Math.max(0,secondSet.measure.counting_measure-intersectionCount)}</SvgText>
          <SvgText x="160" y="139" fill="#8794A7" fontSize="8" textAnchor="middle">Exclusive · shared · exclusive</SvgText>
        </Svg>
        <View style={styles.setVennUnion}><Text style={styles.attentionCaption}>Union cardinality</Text><Text style={styles.setOverlapCount}>{unionCount}</Text></View>
        <Text style={styles.attentionCaption}>Observed event-ID membership overlap. Circle areas are illustrative, not scaled to set size.</Text>
      </View> : null}
      <View style={{flexDirection:"row",flexWrap:"wrap",gap:12}}>
        <Text style={styles.engineValue}>Universe {ledger.universe_count}</Text>
        {ledger.source_event_count != null ? <Text style={styles.engineValue}>Source events {ledger.source_event_count}</Text> : null}
        {ledger.durable_observation_count != null ? <Text style={styles.engineValue}>Stored observations {ledger.durable_observation_count}</Text> : null}
        {ledger.durable_relation_count != null ? <Text style={styles.engineValue}>Stored relations {ledger.durable_relation_count}</Text> : null}
        {ledger.durable_history_complete != null ? <Text style={[styles.engineValue,{color:ledger.durable_history_complete ? "#2563EB" : "#7B8494"}]}>History {ledger.durable_history_complete ? "complete" : "incomplete"}</Text> : null}
        {ledger.relation_coverage_complete != null ? <Text style={[styles.engineValue,{color:ledger.relation_coverage_complete ? "#2563EB" : "#7B8494"}]}>Relation coverage {ledger.relation_coverage_complete ? "complete" : "bounded"}</Text> : null}
        <Text style={styles.engineValue}>Sets {ledger.sets.length}</Text>
        <Text style={styles.engineValue}>Relations {ledger.relations.length}</Text>
        <Text style={styles.engineValue}>Skipped {ledger.skipped_invalid_events}</Text>
        <Text style={styles.engineValue}>Limit {ledger.requested_limit}</Text>
      </View>
      {ledger.universe_truncated ? <Text style={[styles.disclaimer,{color:"#7B8494"}]}>Universe capped at {ledger.requested_limit} source documents. Measures below apply only to this returned sample.</Text> : null}
      <Text style={styles.engineLabel}>SET CARDINALITY MAP · COUNTING MEASURE</Text>
      <View style={{gap:8,padding:10,borderRadius:11,backgroundColor:"#F4F6FA"}}>
        {ledger.sets.map((item) => <View key={"measure-"+item.set_id} style={{flexDirection:"row",alignItems:"center",gap:8}}>
          <Text numberOfLines={1} style={{width:112,color:"#7B8494",fontSize:9}}>{item.label}</Text>
          <View style={{height:9,flex:1,borderRadius:8,backgroundColor:"#DCE4EF",overflow:"hidden"}}>
            <View style={{height:9,width:percentageWidth(item.measure.counting_measure,ledger.universe_count),borderRadius:8,backgroundColor:"#2563EB"}} />
          </View>
          <Text style={{width:24,textAlign:"right",color:"#1D4ED8",fontSize:10,fontWeight:"800"}}>{item.measure.counting_measure}</Text>
        </View>)}
        <Text style={styles.attentionCaption}>Each bar is the exact number of observed event IDs in that set, relative to the returned universe.</Text>
      </View>
      <Text style={styles.engineLabel}>SET INTERSECTION MATRIX · |A ∩ B|</Text>
      <ScrollView horizontal showsHorizontalScrollIndicator={false}>
        <View style={{gap:3,padding:4}}>
          <View style={{flexDirection:"row",alignItems:"center",gap:3}}>
            <View style={{width:106}} />
            {ledger.sets.map((item) => <Text key={"matrix-head-"+item.set_id} style={{width:24,textAlign:"center",color:"#7B8494",fontSize:7,fontWeight:"800"}}>{item.set_id.split("_").map((part)=>part[0]).join("").toUpperCase()}</Text>)}
          </View>
          {ledger.sets.map((item,rowIndex) => <View key={"matrix-row-"+item.set_id} style={{flexDirection:"row",alignItems:"center",gap:3}}>
            <Text numberOfLines={1} style={{width:106,color:"#7B8494",fontSize:8}}>{item.label}</Text>
            {ledger.sets.map((other,columnIndex) => {
              const cell=overlapMatrix[rowIndex][columnIndex];
              return <View key={other.set_id} style={{width:24,height:22,borderRadius:4,alignItems:"center",justifyContent:"center",backgroundColor:"rgba(40,103,220,"+(0.06+cell.intensity*0.42)+")"}}>
                <Text style={{color:"#1D4ED8",fontSize:8,fontWeight:"700"}}>{cell.count}</Text>
              </View>;
            })}
          </View>)}
        </View>
      </ScrollView>
      <Text style={styles.attentionCaption}>Cells show exact shared event-ID counts. Darker cells mean greater overlap relative to the smaller set.</Text>
      <Text style={styles.engineLabel}>SET MEMBERSHIP & MEASURE</Text>
      {ledger.sets.map((item) => <View key={item.set_id} style={{padding:9,borderRadius:9,backgroundColor:"#F4F6FA",gap:4}}>
        <View style={{flexDirection:"row",justifyContent:"space-between",gap:8}}>
          <Text style={styles.traceValue}>{item.label}</Text><Text style={[styles.traceValue,{color:"#2563EB"}]}>{item.measure.counting_measure}</Text>
        </View>
        <Text style={styles.attentionCaption}>Counting measure · trade-size {item.measure.trade_size_measure.toFixed(6)} {item.measure.trade_size_unit} · observed {item.measure.trade_size_observed_count} / missing {item.measure.trade_size_missing_count}</Text>
        <Text style={styles.attentionCaption} numberOfLines={2}>Members: {item.member_event_ids.slice(0,5).join(", ") || "∅"}{item.member_event_ids.length>5 ? " … +" + (item.member_event_ids.length-5) : ""}</Text>
      </View>)}
      <Text style={styles.engineLabel}>RELATION FLOW · 60 SECOND WINDOW</Text>
      {ledger.relations.map((item) => <View key={"flow-"+item.relation_id} style={{padding:9,borderRadius:9,backgroundColor:"#F4F6FA",gap:4}}>
        <View style={{flexDirection:"row",alignItems:"center",gap:6}}>
          <Text numberOfLines={2} style={{flex:1,color:"#2563EB",fontSize:8,fontWeight:"700"}}>{item.source_set.replaceAll("_"," ")}</Text>
          <Svg viewBox="0 0 100 24" width={92} height={24}>
            <Circle cx="7" cy="12" r="4" fill="#2563EB"/>
            <Line x1="12" y1="12" x2="87" y2="12" stroke="#2563EB" strokeWidth={item.edge_count ? 1.8 : .7} strokeDasharray={item.edge_count ? undefined : "2 2"}/>
            <SvgText x="85" y="16" fill="#2563EB" fontSize="10" fontWeight="700">›</SvgText>
            <Circle cx="93" cy="12" r="4" fill="#2563EB"/>
            <SvgText x="50" y="8" fill="#7B8494" fontSize="5" textAnchor="middle">{item.edge_count} edges</SvgText>
          </Svg>
          <Text numberOfLines={2} style={{flex:1,textAlign:"right",color:"#2563EB",fontSize:8,fontWeight:"700"}}>{item.target_set.replaceAll("_"," ")}</Text>
        </View>
        <View style={{flexDirection:"row",justifyContent:"space-between",gap:8}}>
          <Text style={styles.traceValue}>{item.label}</Text><Text style={[styles.traceValue,{color:"#2563EB"}]}>{item.edge_count} edges</Text>
        </View>
        <Text style={styles.attentionCaption}>Mean lag {item.mean_lag_ms == null ? "—" : item.mean_lag_ms.toFixed(1) + " ms"} · {item.interpretation}</Text>
        {item.edges.slice(0,4).map((edge,index) => <Text key={item.relation_id+index} style={styles.attentionCaption}>{edge.from_event_id} → {edge.to_event_id} · {edge.lag_ms} ms</Text>)}
        {item.edge_count > 4 ? <Text style={styles.attentionCaption}>Showing 4 of {item.edge_count} relation edges{item.edges_truncated ? " (sample capped at 100)" : ""}</Text> : null}
      </View>)}
      {ledger.limitations.map((item) => <Text key={item} style={styles.disclaimer}>• {item}</Text>)}
      <Text style={styles.attentionCaption}>Schema {ledger.schema_version} · {ledger.persistence}</Text>
    </>}
  </View>;
}

function historicalProviderId(provider: string, venue: string): string {
  const id=provider.trim().toLowerCase();
  const venueId=venue.trim().toLowerCase();
  if(id.startsWith("mt5_")) return id;
  if(id.includes("exness")) return "exness_public_tick_history";
  if(id.includes("binance")) return "binance_usdm";
  if(["fxpesa","hfm","xm","fxtm"].includes(venueId)) return "mt5_"+venueId;
  return id;
}
function historicalDataMode(provider: string, venue: string): "trade_level"|"proxy" {
  const id=historicalProviderId(provider,venue);
  return id==="exness_public_tick_history"||id.startsWith("mt5_")?"proxy":"trade_level";
}

function MobileBacktestPanel({ symbol, venue, provider, algorithmId, algorithmVersion, algorithmName, mode }: { symbol: string; venue: string; provider: string; algorithmId: string; algorithmVersion: string; algorithmName: string; mode: "Archive" | "Forex" | "Stocks" | "Derivatives" }) {
  const [capital, setCapital] = useState("10000");
  const [fee, setFee] = useState("10");
  const [slippage, setSlippage] = useState("5");
  const [latency, setLatency] = useState("0");
  const [participation, setParticipation] = useState("0.1");
  const [impact, setImpact] = useState("5");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [result, setResult] = useState<QoinBacktestResult | null>(null);
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);
  const [mechanicsOpen, setMechanicsOpen] = useState(false);
  const [statePacedProvider,setStatePacedProvider]=useState(historicalProviderId(provider,venue));
  const [statePacedDatasetId,setStatePacedDatasetId]=useState("");
  const [statePacedMode,setStatePacedMode]=useState<"trade_level"|"proxy">(historicalDataMode(provider,venue));
  const [statePacedBusy,setStatePacedBusy]=useState(false);
  const [statePacedStatus,setStatePacedStatus]=useState("");
  const [statePacedResult,setStatePacedResult]=useState<QoinStatePacedBacktestResult|null>(null);
  useEffect(()=>{setStatePacedProvider(historicalProviderId(provider,venue));setStatePacedMode(provider.toLowerCase().includes("exness")?"proxy":"trade_level");setStatePacedResult(null);},[provider,symbol,venue]);
  const runStatePaced=async()=>{
    const rangeStart=from.trim()?Date.parse(from):NaN;
    const rangeEnd=to.trim()?Date.parse(to):NaN;
    if(!Number.isFinite(rangeStart)||!Number.isFinite(rangeEnd)||rangeStart<=0||rangeEnd<=rangeStart){
      setStatePacedStatus("Enter a bounded start and end date for the Mongo historical replay.");return;
    }
    if(!statePacedProvider.trim()){setStatePacedStatus("Enter the exact provider identifier stored with the historical events.");return;}
    setStatePacedBusy(true);setStatePacedStatus("");setStatePacedResult(null);
    try{
      const output=await runQoinStatePacedBacktest({
        provider:statePacedProvider.trim(),dataset_id:statePacedDatasetId.trim()||undefined,
        symbol,venue,range_start_ms:rangeStart,range_end_ms:rangeEnd,data_mode:statePacedMode,max_events:250000
      });
      setStatePacedResult(output);
      setStatePacedStatus("Mongo historical replay completed with the shared state-paced engine. Decision-only; no orders were submitted.");
    }catch(error){setStatePacedStatus(error instanceof Error?error.message:"State-paced historical replay failed.");}
    finally{setStatePacedBusy(false);}
  };
  const replayDecision = result?.last_decision ? ({
    symbol,
    ...(result.last_decision.engine_mechanics ?? {}),
    action: result.last_decision.action,
    decision: result.last_decision.action as QoinVectorDecision["decision"],
    score: result.last_decision.score ?? undefined,
    alignment: result.last_decision.alignment ?? undefined,
    angle_radians: result.last_decision.angle_radians ?? undefined,
    feature_trace: result.last_decision.feature_trace ?? [],
  } as QoinVectorDecision) : null;
  const run = async () => {
    const initialCapital = Number(capital), feeBps = Number(fee), slippageBps = Number(slippage);
    const latencyMs = Number(latency), participationRate = Number(participation), impactBps = Number(impact);
    const fromMs = from.trim() ? Date.parse(from) : undefined;
    const toMs = to.trim() ? Date.parse(to) : undefined;
    if ((from.trim() && !Number.isFinite(fromMs)) || (to.trim() && !Number.isFinite(toMs)) ||
        (fromMs !== undefined && toMs !== undefined && fromMs > toMs)) {
      setStatus("Enter a valid date range; the start must not be after the end.");
      return;
    }
    if (!Number.isFinite(initialCapital) || initialCapital <= 0 || !Number.isFinite(feeBps) || feeBps < 0 ||
        !Number.isFinite(slippageBps) || slippageBps < 0 || !Number.isInteger(latencyMs) || latencyMs < 0 || latencyMs > 60000 ||
        !Number.isFinite(participationRate) || participationRate <= 0 || participationRate > 1 ||
        !Number.isFinite(impactBps) || impactBps < 0 || impactBps > 1000 || slippageBps + impactBps >= 10000) {
      setStatus("Check capital, non-negative costs, latency (0–60000 ms), participation (0–1] and impact (0–1000 bps).");
      return;
    }
    setBusy(true); setStatus(""); setResult(null);
    try {
      const replay = await runQoinBacktest({
        symbol, venue, algorithm_id: algorithmId, algorithm_version: algorithmVersion, from_ts_ms: fromMs, to_ts_ms: toMs, initial_capital: initialCapital,
        fee_bps: feeBps, slippage_bps: slippageBps, latency_ms: latencyMs,
        max_participation_rate: participationRate, market_impact_bps: impactBps, limit: 10000,
      });
      setResult(replay); setStatus("Replay completed from persisted events only.");
    } catch (error) {
      setStatus(error instanceof Error ? error.message : "Historical replay unavailable.");
    } finally { setBusy(false); }
  };
  const fields: Array<[string, string, (value: string) => void, "decimal-pad" | "default"]> = [
    ["Starting capital", capital, setCapital, "decimal-pad"],
    ["Fee (bps)", fee, setFee, "decimal-pad"],
    ["Slippage (bps)", slippage, setSlippage, "decimal-pad"],
    ["Latency (ms)", latency, setLatency, "decimal-pad"],
    ["Max participation (0–1)", participation, setParticipation, "decimal-pad"],
    ["Market impact (bps)", impact, setImpact, "decimal-pad"],
    ["From (YYYY-MM-DDTHH:mm)", from, setFrom, "default"],
    ["To (YYYY-MM-DDTHH:mm)", to, setTo, "default"],
  ];
  return <View style={styles.mobileBacktest}>
    <View style={styles.liveHeading}><Text style={styles.attentionTitle}>Historical event replay</Text><Text style={styles.attentionCaption}>{algorithmName} · paper only</Text></View>
    <Text style={styles.disclaimer}>Uses stored events for {venue}. No missing history is downloaded. Empty dates use the stored range. Selected algorithm is replayed; no order is sent.</Text>
    <View style={styles.tracePanel}>
      <Text style={styles.attentionTitle}>State-paced engine · Mongo historical replay</Text>
      <Text style={styles.disclaimer}>Shared seven-force engine · five-minute windows · twelve-window memory ring · configured learning-only period. Read-only and decision-only; no orders are sent.</Text>
      <View style={styles.backtestInputWrap}><Text style={styles.engineLabel}>Historical provider ID</Text><TextInput value={statePacedProvider} onChangeText={setStatePacedProvider} autoCapitalize="none" style={styles.backtestInput} placeholder="Exact stored provider ID"/></View>
      <View style={styles.backtestInputWrap}><Text style={styles.engineLabel}>Dataset ID · optional</Text><TextInput value={statePacedDatasetId} onChangeText={setStatePacedDatasetId} autoCapitalize="none" style={styles.backtestInput} placeholder="Exact immutable dataset ID"/></View>
      <View style={{flexDirection:"row",gap:7,flexWrap:"wrap"}}>
        {(["trade_level","proxy"] as const).map(value=><Pressable key={value} onPress={()=>setStatePacedMode(value)} style={{paddingVertical:7,paddingHorizontal:10,borderRadius:18,backgroundColor:statePacedMode===value?"#2563EB":"#F4F6FA"}}><Text style={{fontSize:9,fontWeight:"800",color:statePacedMode===value?"#FFFFFF":"#2563EB"}}>{value==="trade_level"?"Trade-level":"Quote / proxy"}</Text></Pressable>)}
      </View>
      <Pressable onPress={()=>void runStatePaced()} disabled={statePacedBusy} style={[styles.backtestRun,statePacedBusy&&styles.backtestDisabled]}><Text style={styles.backtestRunText}>{statePacedBusy?"Running state-paced replay…":"Run Mongo state-paced replay"}</Text></Pressable>
      {statePacedStatus?<Text accessibilityLiveRegion="polite" style={styles.disclaimer}>{statePacedStatus}</Text>:null}
      {statePacedResult?<>
        <View style={styles.backtestMetrics}>
          {[["Events",String(statePacedResult.events_processed)],["Windows",String(statePacedResult.windows_processed)],["Valid windows",String(statePacedResult.valid_windows)],["BUY / SELL / WAIT",String(statePacedResult.run.aggregate_metrics.buy_count??0)+" / "+String(statePacedResult.run.aggregate_metrics.sell_count??0)+" / "+String(statePacedResult.run.aggregate_metrics.wait_count??0)]].map(([label,value])=><View key={label} style={styles.backtestMetric}><Text style={styles.engineLabel}>{label}</Text><Text style={styles.engineValue}>{value}</Text></View>)}
        </View>
        {statePacedResult.decisions.slice(-30).map((decision,index)=><View key={decision.decision_at_ms+":"+index} style={styles.backtestFill}><Text style={styles.newsMeta}>{new Date(decision.decision_at_ms).toLocaleString()} · {decision.action.toUpperCase()}</Text><Text style={styles.engineValue}>Window {new Date(decision.window_start_ms).toLocaleTimeString()}–{new Date(decision.window_end_ms).toLocaleTimeString()} · {decision.valid_windows} valid · score {decision.score==null?"—":decision.score.toFixed(5)}</Text><Text style={styles.disclaimer}>{decision.reason||"No rejection reason reported."}</Text></View>)}
        <Text style={styles.disclaimer}>Run {statePacedResult.run.run_id} · {statePacedResult.run.data_mode} · decisions_only.</Text>
      </>:null}
    </View>
    <View style={styles.backtestInputs}>
      {fields.map(([label, value, setter, keyboardType]) => (
        <View key={label} style={styles.backtestInputWrap}>
          <Text style={styles.engineLabel}>{label}</Text>
          <TextInput accessibilityLabel={label} value={value} onChangeText={setter} keyboardType={keyboardType} autoCapitalize="none" style={styles.backtestInput} placeholder={label.startsWith("From") || label.startsWith("To") ? "Optional" : undefined} />
        </View>
      ))}
    </View>
    <Pressable onPress={run} disabled={busy} style={[styles.backtestRun, busy && styles.backtestDisabled]}><Text style={styles.backtestRunText}>{busy ? "Replaying…" : "Run historical replay"}</Text></Pressable>
    {status ? <Text accessibilityLiveRegion="polite" style={styles.disclaimer}>{status}</Text> : null}
    {result ? <>
      <View style={styles.backtestMetrics}>
        {[
          ["Net P/L", result.net_pnl.toFixed(4)], ["Return", result.net_return_pct.toFixed(3) + "%"],
          ["Max drawdown", result.max_drawdown_pct.toFixed(3) + "%"], ["Final equity", result.final_equity.toFixed(4)],
          ["Events", String(result.events_replayed)], ["Largest raw-event gap", (result.max_event_gap_ms / 1000).toFixed(1) + "s"],
          ["Gaps over 5 minutes", String(result.event_gaps_over_5m)], ["BUY / SELL / WAIT", result.buy_decisions + " / " + result.sell_decisions + " / " + result.wait_decisions],
          ["Fees", result.fees_paid.toFixed(4)], ["Slippage", result.slippage_paid.toFixed(4)],
          ["Net funding · received +", result.net_funding_cashflow.toFixed(4)], ["Funding settlements", String(result.funding_settlements)],
          ["Market impact", result.market_impact_paid.toFixed(4)], ["Latency", result.latency_ms + " ms"],
        ].map(([label, value]) => <View key={label} style={styles.backtestMetric}><Text style={styles.engineLabel}>{label}</Text><Text style={styles.engineValue}>{value}</Text></View>)}
      </View>
      <Text style={styles.disclaimer}>Strategy {result.strategy_key}@{result.strategy_version} · {result.venue} · {result.events_replayed} observations.</Text>
      {result.execution_stress_scenarios.map((scenario) => <View key={scenario.name} style={styles.backtestFill}>
        <Text style={styles.newsMeta}>{scenario.name} · {scenario.cost_multiplier.toFixed(1)}× execution costs</Text>
        <Text style={styles.engineValue}>Estimated net P/L {scenario.estimated_net_pnl.toFixed(4)} · Return {scenario.estimated_return_pct.toFixed(3)}%</Text>
        <Text style={styles.disclaimer}>Costs are repriced without recomputing fills or liquidity.</Text>
      </View>)}
      {result.unfilled_pending_order ? <Text style={styles.disclaimer}>Unfilled pending {result.unfilled_pending_order.action.toUpperCase()} order · {result.unfilled_pending_order.filled_quantity.toPrecision(6)} filled; {result.unfilled_pending_order.remaining_quantity?.toPrecision(6) ?? "unknown"} remaining.</Text> : null}
      {result.fills.map((fill, index) => <View key={fill.order_id + ":" + index} style={styles.backtestFill}>
        <Text style={styles.newsMeta}>{fill.action} · {new Date(fill.ts_ms).toLocaleString()}</Text>
        <Text style={styles.engineValue}>Price {fill.price.toPrecision(8)} · Qty {fill.quantity.toPrecision(6)}</Text>
        <Text style={styles.disclaimer}>Fee {fill.fee.toFixed(4)} · Slippage {fill.slippage_cost.toFixed(4)} · Impact {fill.market_impact_cost.toFixed(4)} · Realized {fill.realized_pnl.toFixed(4)}</Text>
      </View>)}
      <Text style={styles.traceJson}>{result.assumptions.join("\n")}</Text>
      {result.last_decision ? <Pressable onPress={() => setMechanicsOpen(true)} style={styles.backtestRun}><Text style={styles.backtestRunText}>Inspect replay mechanics</Text></Pressable> : <Text style={styles.disclaimer}>No engine decision was emitted in this replay; mechanics are unavailable rather than inferred.</Text>}
      <Modal visible={mechanicsOpen} animationType="slide" presentationStyle="fullScreen" onRequestClose={() => setMechanicsOpen(false)}>
        <SafeAreaView style={{flex:1,backgroundColor:"#FFFFFF"}}>
          <MobileMechanicsScreen decision={replayDecision} marketState={null} streamStatus="historical replay" mode={mode} symbol={symbol} historicalReplay replayFrames={result.frames} onBack={() => setMechanicsOpen(false)} onNavigateTab={() => setMechanicsOpen(false)} />
        </SafeAreaView>
      </Modal>
    </> : null}
  </View>;
}
type MobileLedgerRecord = { id: string; timestamp: number | null; kind: "decision" | "observation" | "history"; title: string; summary: string; reference: string };
function MobileResearchLedger({ decision, history, events }: { decision: QoinVectorDecision | null; history: QoinVectorHistory[]; events: QoinMarketEvent[] }) {
  const records: MobileLedgerRecord[] = [
    ...events.map((event) => ({
      id: "event:" + event.event_id,
      timestamp: event.ts_ms,
      kind: "observation" as const,
      title: event.event_type.replaceAll("_", " "),
      summary: [event.price != null ? "Price " + event.price : null, event.size != null ? "Size " + event.size : null, event.side ? "Side " + event.side : null, event.funding_rate != null ? "Funding " + event.funding_rate : null].filter(Boolean).join(" · ") || "Provider observation recorded",
      reference: event.event_id,
    })),
    ...history.map((item, index) => ({
      id: "history:" + (item.stored_at || index),
      timestamp: item.stored_at ? Date.parse(item.stored_at) : null,
      kind: "history" as const,
      title: "Historical engine decision · " + item.action.toUpperCase(),
      summary: "Magnitude " + item.magnitude.toFixed(4) + " · " + (item.strategy_version || "strategy version unavailable"),
      reference: item.stored_at || "Historical vector record",
    })),
    ...(decision ? [{
      id: "decision:" + (decision.input_event?.event_id || decision.strategy_version || decision.symbol),
      timestamp: decision.input_event?.event_ts_ms ?? null,
      kind: "decision" as const,
      title: "Latest engine evaluation · " + (decision.action || "wait").toUpperCase(),
      summary: decision.reason || "No rationale was supplied by the engine.",
      reference: decision.input_event?.event_id || "Source event reference unavailable",
    }] : []),
  ].sort((left, right) => (right.timestamp ?? -1) - (left.timestamp ?? -1)).slice(0, 40);
  return <View style={{ gap: 10, padding: 13, borderRadius: 16, borderWidth: 1, borderColor: "#E4EAF3", backgroundColor: "#FFFFFF" }}>
    <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
      <View style={{ flex: 1 }}>
        <Text style={{ color: "#1D4ED8", fontSize: 14, fontWeight: "800" }}>Decision &amp; evidence ledger</Text>
        <Text style={{ marginTop: 4, color: "#7B8494", fontSize: 10 }}>Readable history of engine evaluations and recorded market evidence.</Text>
      </View>
      <Text style={{ color: "#2563EB", fontSize: 10, fontWeight: "800" }}>{records.length} RECORDS</Text>
    </View>
    {records.length ? records.map((record) => <View key={record.id} style={{ padding: 11, borderWidth: 1, borderColor: "#DCE4EF", borderRadius: 11, backgroundColor: record.kind === "decision" ? "#F4F6FA" : "#F4F6FA", gap: 6 }}>
      <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: 6 }}>
        <Text style={{ color: record.kind === "decision" ? "#2563EB" : "#8190A4", fontSize: 9, fontWeight: "800", textTransform: "uppercase" }}>{record.kind}</Text>
        <Text style={{ color: "#7B8494", fontSize: 9 }}>{record.timestamp != null && Number.isFinite(record.timestamp) ? new Date(record.timestamp).toLocaleString() : "Timestamp unavailable"}</Text>
      </View>
      <Text style={{ color: "#1D4ED8", fontSize: 11, fontWeight: "800", textTransform: "capitalize" }}>{record.title}</Text>
      <Text style={{ color: "#7B8494", fontSize: 10, lineHeight: 15 }}>{record.summary}</Text>
      <Text selectable style={{ color: "#7B8494", fontSize: 9 }}>Source reference · {record.reference}</Text>
    </View>) : <View style={{ padding: 14, borderRadius: 11, backgroundColor: "#FFFFFF" }}><Text style={{ color: "#7B8494", fontSize: 11 }}>No persisted evidence or decision records are available for this instrument yet.</Text></View>}
    <Text style={{ color: "#7B8494", fontSize: 9, lineHeight: 14 }}>Read-only research history. This view reflects records returned by the API; it does not claim immutable audit storage or persisted set relationships.</Text>
  </View>;
}


const MOBILE_BROKER_DIRECTORY = [
  {id:"binance_usdm",name:"Binance USD-M",kind:"Crypto exchange",status:"Qoin execution adapter pending",selectable:true},
  {id:"coinbase_advanced_trade",name:"Coinbase Advanced Trade",kind:"Crypto exchange",status:"API listed · Qoin adapter pending",selectable:true},
  {id:"kraken_spot",name:"Kraken Spot",kind:"Crypto exchange",status:"API listed · Qoin adapter pending",selectable:true},
  {id:"bybit",name:"Bybit",kind:"Crypto exchange",status:"API listed · Qoin adapter pending",selectable:true},
  {id:"okx",name:"OKX",kind:"Crypto exchange",status:"API listed · Qoin adapter pending",selectable:true},
  {id:"bitget",name:"Bitget",kind:"Crypto exchange",status:"API listed · Qoin adapter pending",selectable:true},
  {id:"gate_io",name:"Gate.io",kind:"Crypto exchange",status:"API listed · Qoin adapter pending",selectable:true},
  {id:"kucoin",name:"KuCoin",kind:"Crypto exchange",status:"API listed · Qoin adapter pending",selectable:true},
  {id:"deribit",name:"Deribit",kind:"Crypto exchange",status:"API listed · Qoin adapter pending",selectable:true},
  {id:"hyperliquid",name:"Hyperliquid",kind:"Crypto exchange",status:"Wallet authorization and adapter pending",selectable:true},
  {id:"oanda",name:"OANDA",kind:"Forex broker",status:"v20 API listed · Qoin adapter pending",selectable:true},
  {id:"ig",name:"IG",kind:"Forex broker",status:"API listed · account eligibility and adapter pending",selectable:true},
  {id:"fxcm",name:"FXCM",kind:"Forex broker",status:"Trading API listed · Qoin adapter pending",selectable:true},
  {id:"capital_com",name:"Capital.com",kind:"Forex broker",status:"REST/WebSocket API listed · adapter pending",selectable:true},
  {id:"deriv",name:"Deriv",kind:"Forex broker",status:"WebSocket API listed · account authorization pending",selectable:true},
  {id:"xtb",name:"XTB",kind:"Forex broker",status:"xAPI access must be confirmed",selectable:true},
  {id:"pepperstone",name:"Pepperstone",kind:"Forex broker",status:"cTrader API route · Qoin adapter pending",selectable:true},
  {id:"ic_markets",name:"IC Markets",kind:"Forex broker",status:"cTrader API route · Qoin adapter pending",selectable:true},
  {id:"forex_com",name:"FOREX.com",kind:"Forex broker",status:"REST API · regional eligibility pending",selectable:true},
  {id:"cmc_markets",name:"CMC Markets",kind:"Forex broker",status:"API access and Qoin adapter pending",selectable:true},
  {id:"hfm",name:"HFM",kind:"Forex broker",status:"Shared MT5 bridge adapter · account setup required",selectable:true,minimumDeposit:"No account minimum stated for Cent/Premium; payment rail unconfirmed",fundingStatus:"payment_minimum_unconfirmed"},
  {id:"xm",name:"XM",kind:"Forex broker",status:"Shared MT5 bridge adapter · account setup required",selectable:true,minimumDeposit:"$5 (published estimate)",fundingStatus:"above_kes_200_target"},
  {id:"exness",name:"Exness",kind:"Forex broker",status:"Native signed market-data API · order execution disabled",selectable:true,minimumDeposit:"$10 (published estimate)",fundingStatus:"above_kes_200_target"},
  {id:"fxpesa",name:"FXPesa",kind:"Forex broker",status:"Shared MT5 bridge adapter · account setup required",selectable:true,minimumDeposit:"Around $10 (published estimate)",fundingStatus:"above_kes_200_target"},
  {id:"fxtm",name:"FXTM",kind:"Forex broker",status:"Shared MT5 bridge adapter · account setup required",selectable:true,minimumDeposit:"$30 (published estimate)",fundingStatus:"above_kes_200_target"},
] as const;

function MobileBrokerCollectionPanel() {
  const [directory,setDirectory]=useState<Array<{id:string;name:string;kind:string;status:string;selectable:boolean;minimumDeposit?:string;fundingStatus?:string}>>([...MOBILE_BROKER_DIRECTORY]);
  const [selected,setSelected]=useState<string[]>([]);
  const [capital,setCapital]=useState("200");
  const [currency,setCurrency]=useState("KES");
  const [preferencesReady,setPreferencesReady]=useState(false);
  const [readiness,setReadiness]=useState<{selected_count:number;execution_ready_count:number;connected_account_count:number;can_submit:boolean;dispatch_enabled:boolean;message:string;blockers:string[]}|null>(null);
  useEffect(()=>{
    let active=true;
    void getQoinBrokerCatalogue().then((catalogue)=>{if(active)setDirectory(catalogue.items.map((broker)=>({id:broker.id,name:broker.name,kind:broker.provider_kind==="exchange"?"Crypto exchange":"Forex broker",status:"Qoin "+broker.execution_status.replaceAll("_"," "),selectable:broker.selectable,minimumDeposit:broker.published_minimum_deposit,fundingStatus:broker.kes_200_funding_status})));}).catch(()=>undefined);
    void AsyncStorage.getItem("qoin:broker-routing-preferences").then((raw)=>{
      if(!active||!raw)return;
      try{const parsed:unknown=JSON.parse(raw);if(Array.isArray(parsed))setSelected(parsed.filter((id):id is string=>typeof id==="string"&&MOBILE_BROKER_DIRECTORY.some((broker)=>broker.id===id&&broker.selectable)).slice(0,20));}catch{/* Ignore invalid local preference data. */}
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
  return <View style={{gap:11,padding:14,borderWidth:1,borderColor:"#E4EAF3",borderRadius:15,backgroundColor:"#FFFFFF"}}>
    <View style={{flexDirection:"row",justifyContent:"space-between",gap:8,alignItems:"center"}}><View style={{flex:1,gap:4}}><Text style={styles.kicker}>EXECUTION VENUES</Text><Text style={styles.newsTitle}>Broker collection</Text><Text style={styles.noteCopy}>Choose providers for Qoin’s execution-readiness check. Users verify their email with Qoin; broker credentials are provisioned by the operator and are not entered here. Trades remain blocked until each selected account is verified.</Text></View><Text style={styles.coverageStatus}>{selected.length}/20</Text></View>
    {directory.map((broker)=><View key={broker.id} style={{gap:6,paddingVertical:10,borderTopWidth:1,borderTopColor:"#DCE4EF"}}>
      <View style={{flexDirection:"row",alignItems:"center",justifyContent:"space-between",gap:8}}><View style={{flex:1,gap:3}}><Text style={{color:"#1D4ED8",fontSize:12,fontWeight:"800"}}>{broker.name}</Text><Text style={{color:"#7B8494",fontSize:8}}>{broker.kind}</Text></View>
        {broker.selectable?<Pressable accessibilityRole="button" accessibilityState={{selected:selected.includes(broker.id)}} onPress={()=>setSelected((current)=>current.includes(broker.id)?current.filter((id)=>id!==broker.id):current.length<20?[...current,broker.id]:current)} style={{paddingVertical:7,paddingHorizontal:12,borderRadius:20,backgroundColor:selected.includes(broker.id)?"#EEF3FF":"#EDF3FF"}}><Text style={{color:selected.includes(broker.id)?"#2563EB":"#2563EB",fontSize:9,fontWeight:"800"}}>{selected.includes(broker.id)?"Selected":"Select"}</Text></Pressable>:<Text style={{color:"#7B8494",fontSize:8,fontWeight:"800"}}>DATA ONLY</Text>}
      </View>
      <Text style={{color:"#7B8494",fontSize:9,lineHeight:14}}>{broker.status}</Text>
      {broker.minimumDeposit?<Text style={{color:"#7B8494",fontSize:8}}>Published minimum: {broker.minimumDeposit}</Text>:null}
      {broker.fundingStatus?<Text style={{color:"#7B8494",fontSize:8}}>KSh 200 target: {broker.fundingStatus.replaceAll("_"," ")}</Text>:null}
    </View>)}
    <View accessibilityLiveRegion="polite" style={{gap:5,padding:11,borderRadius:11,backgroundColor:"#F4F6FA"}}><Text style={styles.engineLabel}>TRADE CONNECTION STATUS</Text><Text style={styles.engineValue}>{readiness?`${readiness.connected_account_count} connected · ${readiness.execution_ready_count}/${readiness.selected_count} ready · ${readiness.dispatch_enabled?"Dispatch enabled":"Dispatch blocked"}`:"Checking selected providers…"}</Text><Text style={styles.coverageDisclaimer}>{readiness?.message||"Waiting for broker readiness API."}</Text>{readiness?.blockers?.map((item)=><Text key={item} style={styles.coverageDisclaimer}>{item}</Text>)}</View>
    <View style={{gap:7,padding:11,borderRadius:11,backgroundColor:"#FFFFFF"}}>
      <Text style={styles.engineLabel}>PORTFOLIO BASE CURRENCY</Text>
      <View style={{flexDirection:"row",flexWrap:"wrap",gap:6}}>{["USD","EUR","GBP","KES","USDT"].map((value)=><Pressable key={value} onPress={()=>setCurrency(value)} style={{paddingVertical:6,paddingHorizontal:10,borderRadius:18,backgroundColor:currency===value?"#F4F6FA":"#FFFFFF",borderWidth:1,borderColor:currency===value?"#9AB8F1":"#E1E8F1"}}><Text style={{color:currency===value?"#2563EB":"#8794A7",fontSize:8,fontWeight:"800"}}>{value}</Text></Pressable>)}</View>
      <Text style={styles.engineLabel}>EQUAL TARGET NOTIONAL · {currency} · PREVIEW</Text>
      <TextInput value={capital} onChangeText={setCapital} keyboardType="decimal-pad" accessibilityLabel={"Portfolio notional in "+currency+" for allocation preview"} style={[styles.backtestInput,{backgroundColor:"#FFFFFF"}]} placeholder="Portfolio notional"/>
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



function DemoMechanicsChatLibrary() {
  const [expanded,setExpanded]=useState<string|null>(null);
  return <View style={{marginTop:18,padding:12,borderRadius:14,backgroundColor:"#F4F6FA",borderWidth:1,borderColor:"#DCE4EF",gap:8}}>
    <Text style={{color:"#2563EB",fontSize:8,fontWeight:"800",letterSpacing:1}}>MECHANICS LIBRARY · SAMPLE</Text>
    <Text style={{color:"#1D4ED8",fontSize:16,fontWeight:"800"}}>Research conversations</Text>
    <Text style={{color:"#7B8494",fontSize:9,lineHeight:14}}>Twenty structured examples covering model mechanics, market data, risk and research validation.</Text>
    {DEMO_MECHANICS_CHATS.map((chat,index)=><View key={chat.id} style={{borderRadius:10,backgroundColor:"#FFFFFF",overflow:"hidden"}}>
      <Pressable onPress={()=>setExpanded((current)=>current===chat.id?null:chat.id)} style={{padding:11,flexDirection:"row",alignItems:"center",gap:9}}><Text style={{color:"#2563EB",fontSize:8,fontWeight:"800"}}>{String(index+1).padStart(2,"0")}</Text><View style={{flex:1,gap:3}}><Text style={{color:"#1D4ED8",fontSize:10,fontWeight:"800"}}>{chat.title}</Text><Text style={{color:"#7B8494",fontSize:8}}>{chat.topic} · {chat.updated}</Text></View><Text style={{color:"#2563EB",fontSize:16}}>{expanded===chat.id?"−":"+"}</Text></Pressable>
      {expanded===chat.id?<View style={{padding:10,paddingTop:0,gap:8}}><View style={{padding:9,borderRadius:8,backgroundColor:"#F4F6FA"}}><Text style={{color:"#2563EB",fontSize:7,fontWeight:"800"}}>QUESTION</Text><Text style={{color:"#7B8494",fontSize:9,lineHeight:14,marginTop:4}}>{chat.prompt}</Text></View><View style={{padding:9,borderRadius:8,backgroundColor:"#F4F6FA"}}><Text style={{color:"#2563EB",fontSize:7,fontWeight:"800"}}>QOIN EXPLANATION · SAMPLE</Text><Text style={{color:"#1D4ED8",fontSize:9,lineHeight:14,marginTop:4}}>{chat.response}</Text></View><Text style={{color:"#2563EB",fontSize:8,fontWeight:"800"}}>NEXT CHECK</Text><Text style={{color:"#7B8494",fontSize:9,lineHeight:14}}>{chat.followUp}</Text><Text style={{color:"#7B8494",fontSize:8}}>{chat.method}</Text></View>:null}
    </View>)}
    <Text style={{color:"#7B8494",fontSize:8,lineHeight:13}}>{DEMO_CONTENT_NOTICE}</Text>
  </View>;
}

export function ArchiveExploreScreen({ mode, onAuthRequested, onHeaderVisibilityChange, onNavigateTab }: Props) {
  const { height: windowHeight } = useWindowDimensions();
  const instrumentCardHeight = Math.max(420, windowHeight - 250);
  const lastScrollYRef = useRef(0);
  const downScrollDistanceRef = useRef(0);
  useEffect(() => {
    lastScrollYRef.current = 0;
    downScrollDistanceRef.current = 0;
    onHeaderVisibilityChange?.(true);
  }, [mode, onHeaderVisibilityChange]);
  const handleWorkspaceScroll = (event: { nativeEvent: { contentOffset: { y: number } } }) => {
    const nextY = Math.max(0, event.nativeEvent.contentOffset.y);
    const delta = nextY - lastScrollYRef.current;
    if (nextY <= 0 || delta < 0) {
      downScrollDistanceRef.current = 0;
      onHeaderVisibilityChange?.(true);
    } else if (delta > 0) {
      downScrollDistanceRef.current += delta;
      if (downScrollDistanceRef.current >= 6) onHeaderVisibilityChange?.(false);
    }
    lastScrollYRef.current = nextY;
  };
  const [items, setItems] = useState<Instrument[]>([]);
  const [stockRegistrySymbols, setStockRegistrySymbols] = useState<Set<string>>(() => new Set());
  const [selected, setSelected] = useState<Instrument | null>(null);
  const [mechanicsTab, setMechanicsTab] = useState<"vector" | "sets">("vector");
  const [vector, setVector] = useState<QoinVectorDecision | null>(null);
  const [strategy, setStrategy] = useState<QoinStrategy | null>(null);
  const [catalogue, setCatalogue] = useState<QoinAlgorithmCatalogue | null>(null);
  const [catalogueStatus, setCatalogueStatus] = useState("loading");
  const [vectorLoading, setVectorLoading] = useState(false);
  const [vectorError, setVectorError] = useState("");
  const [registryError, setRegistryError] = useState("");
  const [vectorHistory, setVectorHistory] = useState<QoinVectorHistory[]>([]);
  const [rawEvents, setRawEvents] = useState<QoinMarketEvent[]>([]);
  const [setLedger, setSetLedger] = useState<QoinSetLedger | null>(null);
  const [setLedgerStatus, setSetLedgerStatus] = useState("Select an instrument to inspect V2 sets.");
  const [showRawEvents, setShowRawEvents] = useState(true);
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
  const [accountOpen, setAccountOpen] = useState(false);
  const [profileOpen, setProfileOpen] = useState(false);
  const [qoinUser, setQoinUser] = useState<QoinUser | null>(null);
  const [algorithmBySymbol, setAlgorithmBySymbol] = useState<Record<string, 0 | 1>>({});
  const [selectedAlgorithmBySymbol, setSelectedAlgorithmBySymbol] = useState<Record<string,string>>({});
  const [algorithmDecisions, setAlgorithmDecisions] = useState<Record<string,QoinVectorDecision>>({});
  const [algorithmPickerSymbol, setAlgorithmPickerSymbol] = useState<string|null>(null);
  const selectedAlgorithmId = selected ? (selectedAlgorithmBySymbol[selected.engineSymbol] || "qoin-vector-baseline") : "qoin-vector-baseline";
  const selectedAlgorithm = catalogue?.algorithms.find((item)=>item.algorithm_id===selectedAlgorithmId);
  const [cardLedgers, setCardLedgers] = useState<Record<string,QoinSetLedger>>({});
  const [cardLedgerStatus, setCardLedgerStatus] = useState<Record<string,"loading"|"unavailable">>({});
  const cardLedgerRequestsRef = useRef<Set<string>>(new Set());
  const loadCardLedger = (item: Instrument) => {
    if (cardLedgers[item.symbol] || cardLedgerRequestsRef.current.has(item.symbol)) return;
    cardLedgerRequestsRef.current.add(item.symbol);
    setCardLedgerStatus((current)=>({...current,[item.symbol]:"loading"}));
    void getQoinSetLedger(item.engineSymbol,1000,item.engineVenue).then((ledger)=>setCardLedgers((current)=>({...current,[item.symbol]:ledger}))).catch(()=>setCardLedgerStatus((current)=>({...current,[item.symbol]:"unavailable"}))).finally(()=>cardLedgerRequestsRef.current.delete(item.symbol));
  };
  const [viewModeBySymbol, setViewModeBySymbol] = useState<Record<string, "live" | "backtest">>({});
  const [viewModesReady, setViewModesReady] = useState(false);
  const selectedMode = selected ? (viewModeBySymbol[selected.symbol] || "live") : "live";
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
  const archivedSymbolsRef = useRef<string[] | null>(null);
  const pendingArchiveActionRef = useRef<{ symbol: string; archived: boolean } | null>(null);
  const pendingAlgorithmActionRef = useRef<{ symbol: string; algorithmId: string } | null>(null);
  const pendingAccountPageRef = useRef<"profile" | "notifications" | null>(null);
  const pendingInstrumentRef = useRef<Instrument | null>(null);
  useEffect(() => {
    let active = true;
    let generation = 0;
    try {
      const unsubscribe = subscribeQoinAuth((user) => {
        const requestGeneration = ++generation;
        setQoinUser(user);
        archivedSymbolsRef.current = null;
        if (!user) {
          setItems((current) => current.map((item) => ({ ...item, archived: false })));
          return;
        }
        void getQoinArchivedSymbols().then((symbols) => {
          if (!active || requestGeneration !== generation) return;
          const pendingAction = pendingArchiveActionRef.current;
          let nextSymbols = symbols;
          if (pendingAction?.archived && !symbols.includes(pendingAction.symbol)) nextSymbols = [...symbols, pendingAction.symbol];
          if (pendingAction && !pendingAction.archived) nextSymbols = symbols.filter((symbol) => symbol !== pendingAction.symbol);
          pendingArchiveActionRef.current = null;
          archivedSymbolsRef.current = nextSymbols;
          setItems((current) => current.map((item) => ({ ...item, archived: nextSymbols.includes(item.symbol) })));
          const pendingInstrument = pendingInstrumentRef.current;
          if (pendingInstrument) {
            pendingInstrumentRef.current = null;
            setSelected({ ...pendingInstrument, archived: nextSymbols.includes(pendingInstrument.symbol) });
          }
          if (pendingAction) {
            setSelected((current) => current?.symbol === pendingAction.symbol ? { ...current, archived: pendingAction.archived } : current);
            if (nextSymbols !== symbols) void saveQoinArchivedSymbols(nextSymbols).catch((error) => Alert.alert("Archive could not be saved", error instanceof Error ? error.message : "Try again."));
          }
          const pendingAccountPage = pendingAccountPageRef.current;
          if (pendingAccountPage) { pendingAccountPageRef.current = null; if (pendingAccountPage === "profile") setProfileOpen(true); else setNotificationsOpen(true); }
        }).catch((error) => {
          if (active && requestGeneration === generation) Alert.alert("Archive unavailable", "Your Archive could not be synchronized. Please try again.");
        });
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
      if(active)setSelectedAlgorithmBySymbol(Object.fromEntries(items.map((item)=>[item.symbol,item.algorithm_id==="qoin-flow-momentum"?"qoin-vector-baseline":item.algorithm_id])));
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
      if(selected?.symbol===item.symbol){setVector(decision);setMechanicsTab(algorithmId==="qoin-measure-ledger-v2"?"sets":"vector");}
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
  const unreadNotifications = notifications.filter((item) => !item.read).length;
  const addNotification = (notification: QoinNotification) => {
    setNotifications((current) => current.some((item) => item.id === notification.id) ? current : [notification, ...current].slice(0, 100));
    void recordQoinNotification({ event_id: notification.id, symbol: notification.symbol, title: notification.title, body: notification.body, kind: notification.kind, details: notification.details })
      .then((stored) => setNotifications((current) => current.map((item) => item.id === notification.id ? { ...item, id: stored.id } : item)))
      .catch(() => { /* Keep the local live alert available during API outages. */ });
  };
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
  const archived = useMemo(() => items.filter((item) => item.archived), [items]);
  const instruments = items;
  const decisionStrategy = strategy;
  const discovered = useMemo(() => items.filter((item) => !item.archived && ["equity", "equities", "stocks"].includes(item.market.toLowerCase())), [items]);
  const stockInstruments = useMemo(() => items.filter((item) => !item.archived && stockRegistrySymbols.has(item.engineSymbol.toUpperCase())), [items, stockRegistrySymbols]);
  const forexInstruments = useMemo(() => items.filter((item) => !item.archived && /forex|foreign.?exchange|currency|\bfx\b/i.test(item.market + " " + item.symbol)), [items]);
  const derivativeInstruments = useMemo(() => items.filter((item) => !item.archived && /derivative|future|option|perpetual|swap/i.test(item.market + " " + item.symbol)), [items]);
  const requireAuthentication = (_reason = "Sign in to access this private Qoin feature.") => {
    setAccountOpen(false);
    onAuthRequested();
  };
  const openInstrument = (item: Instrument) => {
    setMechanicsTab((selectedAlgorithmBySymbol[item.engineSymbol]||"qoin-vector-baseline")==="qoin-measure-ledger-v2"?"sets":"vector");
    setSelected(item);
  };
  const switchInstrumentMode = (item: Instrument, nextMode: "live" | "backtest") => {
    setViewModeBySymbol((current) => ({ ...current, [item.symbol]: nextMode }));
    setMechanicsTab((selectedAlgorithmBySymbol[item.engineSymbol]||"qoin-vector-baseline")==="qoin-measure-ledger-v2"?"sets":"vector");
    setSelected(item);
  };
  const toggle = (symbol: string) => {
    const target = items.find((item) => item.symbol === symbol);
    if (!target) return;
    if (!qoinUser) {
      pendingArchiveActionRef.current = { symbol, archived: !target.archived };
      requireAuthentication(target.archived ? "Sign in to remove this instrument from your private Archive." : "Sign in to save this instrument to your private Archive.");
      return;
    }
    if (archivedSymbolsRef.current === null) {
      Alert.alert("Archive syncing", "Your saved archive is still loading. Please try again in a moment.");
      return;
    }
    const previousSymbols = archivedSymbolsRef.current;
    const nextSymbols = target.archived
      ? previousSymbols.filter((value) => value !== symbol)
      : [...previousSymbols, symbol];
    archivedSymbolsRef.current = nextSymbols;
    setItems((current) => current.map((item) => item.symbol === symbol ? { ...item, archived: !item.archived } : item));
    setSelected((current) => current?.symbol === symbol ? { ...current, archived: !current.archived } : current);
    void saveQoinArchivedSymbols(nextSymbols).catch((error) => {
      if (archivedSymbolsRef.current === nextSymbols) {
        archivedSymbolsRef.current = previousSymbols;
        setItems((current) => current.map((item) => ({ ...item, archived: previousSymbols.includes(item.symbol) })));
        setSelected((current) => current?.symbol === symbol ? { ...current, archived: target.archived } : current);
      }
      Alert.alert("Archive could not be saved", "Please check your connection and try again.");
    });
  };
  useEffect(() => { let active = true; getQoinAlgorithmCatalogue().then((data) => { if (active) { setCatalogue(data); setCatalogueStatus("loaded"); } }).catch(() => { if (active) setCatalogueStatus("unavailable"); }); return () => { active = false; }; }, []);
  useEffect(() => {
    let active = true;
    getQoinInstruments().then(({ items }) => {
      if (!active) return;
      const colors = ["#2563EB", "#3B82F6", "#60A5FA", "#93C5FD", "#64748B", "#94A3B8"];
      const canonicalItems = items.filter((item): item is typeof item & { venue_id: string } =>
        typeof item.venue_id === "string" && item.venue_id.trim().length > 0);
      const missingVenueCount = items.length - canonicalItems.length;
      setRegistryError(missingVenueCount ? `${missingVenueCount} registry entries were excluded because they lack a canonical venue ID.` : "");
      setItems(canonicalItems.map((item, index) => ({
        symbol: item.symbol, engineSymbol: item.engine_symbol, name: item.name,
        market: item.asset_class, detail: item.description, venue: item.venue, engineVenue: item.venue_id, provider: item.provider, providerStatus: item.provider_status, quoteCurrency: item.quote_currency || undefined,
        archived: archivedSymbolsRef.current?.includes(item.symbol) ?? false, tint: colors[index % colors.length],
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
  useEffect(() => { getQoinStrategy().then(setStrategy).catch(() => setStrategy(null)); }, []);
  const data = mode === "Archive" ? archived : mode === "Forex" ? forexInstruments : mode === "Stocks" ? stockInstruments : derivativeInstruments;
  void news;
  void newsStatus;
  void newsCategory;
  void macroEvents;
  void calendarStatus;
  void MobileBrokerCollectionPanel;
  void MobileOperatingCyclePanel;
  useEffect(() => {
    if(selected) setMechanicsTab(selectedAlgorithmId==="qoin-measure-ledger-v2"?"sets":"vector");
  },[selected?.engineSymbol,selectedAlgorithmId]);

  useEffect(() => {
    if (!selected) {
      setVector(null);
      setVectorError("");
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
  }, [selected?.engineSymbol, selectedAlgorithmId, qoinUser?.uid]);
  useEffect(() => {
    if (!selected) { setVectorHistory([]); setRawEvents([]); setSetLedger(null); setSetLedgerStatus("Select an instrument to inspect V2 sets."); setMarketState(null); setLastEvent(null); return; }
    let active = true;
    setVectorHistory([]);
    setRawEvents([]);
    setSetLedger(null);
    setSetLedgerStatus("Loading set memberships and temporal relations…");
    getQoinMarketState(selected.engineSymbol, selected.engineVenue).then((state) => { if (active) setMarketState(state); }).catch(() => undefined);
    getQoinSetLedger(selected.engineSymbol, 1000, selected.engineVenue).then((result) => { if (active) { setSetLedger(result); setSetLedgerStatus("Loaded"); } }).catch((error: unknown) => { if (active) setSetLedgerStatus("Research relations are temporarily unavailable."); });
    if (selectedAlgorithmId==="qoin-vector-baseline") getInstrumentVectorHistory(selected.engineSymbol, 500, selected.engineVenue).then((result) => { if (active) setVectorHistory(result.items); }).catch(() => undefined); else setVectorHistory([]);
    getQoinEvents(selected.engineSymbol, 1000, selected.engineVenue).then((result) => { if (active) { setRawEvents(result.items.slice().reverse()); const latest = result.items[result.items.length - 1]; setLastEvent(latest ? { event_id: latest.event_id, venue: latest.venue, symbol: latest.symbol, event_type: latest.event_type, ts_ms: latest.ts_ms, price: latest.price, size: latest.size, side: latest.side, bid: latest.bid, ask: latest.ask, bid_size: latest.bid_size, ask_size: latest.ask_size, funding_rate: latest.funding_rate, open_interest: latest.open_interest, liquidation_side: latest.liquidation_side } : null); } }).catch(() => undefined);
    return () => { active = false; };
  }, [selected?.engineSymbol, selectedAlgorithmId, qoinUser?.uid]);

  useEffect(() => {
    const symbols = items.map((item) => item.engineSymbol);
    if (!symbols.length) return;
    let active = true;
    let ledgerRefreshTimer: ReturnType<typeof setTimeout> | null = null;
    let ledgerRefreshInFlight = false;
    let ledgerRefreshQueued = false;
    const refreshSetLedger = async () => {
      if (!active || !selected) return;
      if (ledgerRefreshInFlight) { ledgerRefreshQueued = true; return; }
      ledgerRefreshInFlight = true;
      try {
        const result = await getQoinSetLedger(selected.engineSymbol, 1000, selected.engineVenue);
        if (active) {
          setSetLedger(result);
          setSetLedgerStatus("Live · " + new Date().toLocaleTimeString());
        }
      } catch (error) {
        if (active) setSetLedgerStatus(error instanceof Error ? "Refresh failed · " + error.message : "Set ledger refresh failed");
      } finally {
        ledgerRefreshInFlight = false;
        if (ledgerRefreshQueued && active) { ledgerRefreshQueued = false; void refreshSetLedger(); }
      }
    };
    const scheduleSetLedgerRefresh = () => {
      if (!selected || ledgerRefreshTimer) return;
      setSetLedgerStatus("New evidence · rebuilding V2 projection…");
      ledgerRefreshTimer = setTimeout(() => { ledgerRefreshTimer = null; void refreshSetLedger(); }, 450);
    };
    const unsubscribe = subscribeQoinStream(symbols, (update) => {
      if (!active) return;
      if (update.type === "market.update" && update.symbol) {
        const symbol = update.symbol.toUpperCase();
        if (update.decision?.action) {
          const action = update.decision.action.toUpperCase();
          const previous = previousActionRef.current[symbol];
          if ((action === "BUY" || action === "SELL") && previous !== action) {
            addNotification({ id: "signal-" + symbol + "-" + action + "-" + (update.server_ts_ms || Date.now()), symbol, title: symbol + " research signal: " + action, body: (update.decision.reason || "The engine decision changed.") + " Magnitude " + (update.decision.magnitude ?? 0).toFixed(3) + ". Research only; no order was placed.", kind: "signal", createdAt: update.server_ts_ms || Date.now(), read: false, details: JSON.stringify(update.decision, null, 2) });
          }
          previousActionRef.current[symbol] = action;
        }
        if (update.event && (update.event.event_type === "liquidation" || update.event.liquidation_side)) {
          const eventId = update.event.event_id || symbol + "-" + (update.event.ts_ms || update.server_ts_ms || Date.now());
          if (!notifiedEventIdsRef.current.has(eventId)) {
            notifiedEventIdsRef.current.add(eventId);
            addNotification({ id: "liquidation-" + eventId, symbol, title: symbol + " liquidation event", body: "Liquidation side: " + (update.event.liquidation_side || update.event.side || "not supplied") + ". Price: " + (update.event.price ?? "not supplied") + ".", kind: "liquidation", createdAt: update.event.ts_ms || update.server_ts_ms || Date.now(), read: false, details: JSON.stringify(update.event, null, 2) });
          }
        }
        setLiveBySymbol((current) => ({ ...current, [symbol]: { state: update.state, decision: update.decision, event: update.event } }));
        if (selected?.engineSymbol.toUpperCase() === symbol) {
          if (update.state) setMarketState(update.state);
          if (update.event) {
            setLastEvent(update.event);
            setRawEvents((current) => [{
              ...update.event,
              event_id: update.event?.event_id || String(update.server_ts_ms || Date.now()),
              venue: update.event?.venue || "stream", symbol,
              event_type: update.event?.event_type || "unknown",
              ts_ms: update.event?.ts_ms || update.server_ts_ms || Date.now(),
            } as QoinMarketEvent, ...current].slice(0, 1000));
          }
          if (update.event) scheduleSetLedgerRefresh();
          if (update.decision && selectedAlgorithmId==="qoin-vector-baseline") {
            setVector(update.decision);
            setVectorHistory((current) => [...current.slice(-499), {
              symbol: update.decision!.symbol, decision_vector: update.decision!.decision_vector || [0, 0],
              magnitude: update.decision!.magnitude || 0, angle_radians: update.decision!.angle_radians || 0,
              action: update.decision!.action || "wait", strategy_version: update.decision!.strategy_version,
              stored_at: new Date(update.server_ts_ms || Date.now()).toISOString(),
            }]);
          }
        }
      }
      if (update.type === "stream.gap") {
        setStreamStatus("gap — resynchronizing snapshots");
        if (selected) {
          setSetLedgerStatus("Stream gap · restoring authoritative snapshots…");
          void Promise.all([
            (qoinUser ? getQoinAlgorithmDecision(selected.engineSymbol, selected.engineVenue) : getInstrumentVector(selected.engineSymbol, selected.engineVenue)),
            getInstrumentVectorHistory(selected.engineSymbol, 500, selected.engineVenue),
            getQoinEvents(selected.engineSymbol, 1000, selected.engineVenue),
            getQoinSetLedger(selected.engineSymbol, 1000, selected.engineVenue),
          ]).then(([decision, history, events, ledger]) => {
            if (!active) return;
            if (decision.action || decision.decision_vector) setVector(decision);
            setVectorHistory(history.items);
            setRawEvents(events.items.slice().reverse());
            setSetLedger(ledger);
            setSetLedgerStatus("Resynchronized · " + new Date().toLocaleTimeString());
          }).catch((error: unknown) => {
            if (active) setSetLedgerStatus(error instanceof Error ? "Resynchronization failed · " + error.message : "Resynchronization failed");
          });
        }
      }
    }, setStreamStatus);
    return () => { active = false; if (ledgerRefreshTimer) clearTimeout(ledgerRefreshTimer); unsubscribe(); };
  }, [items, selected?.engineSymbol, selectedAlgorithmId]);

  useEffect(() => {
    const current = selected ? liveBySymbol[selected.engineSymbol.toUpperCase()] : undefined;
    setMarketState(current?.state || null);
    setLastEvent(current?.event || null);
  }, [selected?.engineSymbol, liveBySymbol]);

  const bullish = vector?.decision_vector?.[0] ?? 0;
  const bearish = vector?.decision_vector?.[1] ?? 0;
  const vectorPoints = [...vectorHistory, ...(vector?.decision_vector ? [{ decision_vector: vector.decision_vector } as QoinVectorHistory] : [])];
  const vectorScale = Math.max(0.35, ...vectorPoints.flatMap((item) => item.decision_vector));
  const trajectoryPoints = vectorPoints.map((item) => (10 + item.decision_vector[0] / vectorScale * 80) + "," + (90 - item.decision_vector[1] / vectorScale * 80)).join(" ");
  const vectorX = 10 + (bullish / vectorScale) * 80;
  const vectorY = 90 - (bearish / vectorScale) * 80;

  return (
    <SafeAreaView style={styles.screen} edges={["top"]}>
      <ScrollView contentContainerStyle={styles.content} keyboardShouldPersistTaps="handled" onScroll={handleWorkspaceScroll} scrollEventThrottle={16}>
        <View style={styles.topline}><Text style={styles.brand}>qoin</Text><View style={styles.topActions}><Pressable accessibilityRole="button" accessibilityLabel="Open account menu" onPress={() => setAccountOpen(true)} style={styles.avatar}><Text style={styles.avatarText}>{(qoinUser?.displayName || qoinUser?.email || "Q").slice(0,1).toUpperCase()}</Text></Pressable></View></View>
                
        {mode !== "Archive" && registryError ? <Text accessibilityRole="alert" style={styles.disclaimer}>Instrument registry unavailable: {registryError}. No sample instruments are being substituted.</Text> : null}
         {data.length ? <View style={styles.instrumentList}>
          {data.map((item) => {
            const snapshot = liveBySymbol[item.engineSymbol.toUpperCase()];
            const decision = algorithmDecisions[item.symbol] || snapshot?.decision;
            return <View key={item.symbol} style={[styles.instrumentListRow, { height: instrumentCardHeight, marginHorizontal: 4, marginBottom: 12, padding: 17, borderWidth: 1, borderColor: "#DCE4EF", borderRadius: 16, backgroundColor: "#FFFFFF" }]}>
              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 12 }}>
                <View style={{ flexDirection: "row", alignItems: "center", flex: 1, minWidth: 0, gap: 11 }}>
                  <View style={[styles.assetMark, { width: 44, height: 44, borderRadius: 13, backgroundColor: "#F4F6FA" }]}><Text style={[styles.assetMarkText, { color: "#2563EB", fontSize: 16 }]}>{item.symbol.slice(0,1)}</Text></View>
                  <View style={styles.instrumentListCopy}>
                    <Text numberOfLines={2} style={[styles.assetName, { fontSize: 16 }]}>{item.name}</Text>
                    <Text style={styles.assetMeta}>{item.symbol} · {item.market}</Text>
                  </View>
                </View>
                {mode !== "Archive" ? <Pressable accessibilityRole="button" accessibilityLabel={`Add ${item.symbol} to Archive`} onPress={() => toggle(item.symbol)} style={[styles.listAdd, { width: 38, height: 38, borderRadius: 19, marginLeft: 0, backgroundColor: "#F4F6FA" }]}><Text style={[styles.addText, { color: "#2563EB" }]}>＋</Text></Pressable> : null}
              </View>
              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingTop: 12 }}>
                <Text style={{ color: "#7B8494", fontSize: 8, fontWeight: "900", letterSpacing: 1 }}>RESEARCH MODE</Text>
                <View style={{ flexDirection: "row", gap: 4, padding: 3, borderRadius: 20, backgroundColor: "#EEF3FF" }}>
                  <Pressable accessibilityRole="button" accessibilityState={{ selected: (viewModeBySymbol[item.symbol] || "live") === "live" }} onPress={() => switchInstrumentMode(item, "live")} style={{ paddingVertical: 7, paddingHorizontal: 12, borderRadius: 16, backgroundColor: (viewModeBySymbol[item.symbol] || "live") === "live" ? "#2563EB" : "transparent" }}><Text style={{ color: (viewModeBySymbol[item.symbol] || "live") === "live" ? "#FFFFFF" : "#2563EB", fontSize: 9, fontWeight: "900" }}>Live</Text></Pressable>
                  <Pressable accessibilityRole="button" accessibilityState={{ selected: viewModeBySymbol[item.symbol] === "backtest" }} onPress={() => switchInstrumentMode(item, "backtest")} style={{ paddingVertical: 7, paddingHorizontal: 12, borderRadius: 16, backgroundColor: viewModeBySymbol[item.symbol] === "backtest" ? "#2563EB" : "transparent" }}><Text style={{ color: viewModeBySymbol[item.symbol] === "backtest" ? "#FFFFFF" : "#2563EB", fontSize: 9, fontWeight: "900" }}>Backtest</Text></Pressable>
                </View>
              </View>
              <Pressable onPress={() => openInstrument(item)} style={{ flex: 1, justifyContent: "center", gap: 13, paddingVertical: 18 }}>
                <Text style={{ color: "#7B8494", fontSize: 8, fontWeight: "800", letterSpacing: 1 }}>INSTRUMENT OVERVIEW</Text>
                <Text style={{ color: "#1D4ED8", fontSize: 14, lineHeight: 22 }}>{item.detail || "Open this instrument to inspect its market observations, research decision and mechanics."}</Text>
                <View style={{ padding: 14, borderRadius: 12, backgroundColor: "#FFFFFF", gap: 7 }}>
                  <Text style={{ color: "#7B8494", fontSize: 8, fontWeight: "800", letterSpacing: 1 }}>LATEST OBSERVATION</Text>
                  <Text style={{ color: "#1D4ED8", fontSize: 25, fontWeight: "800" }}>{snapshot?.state?.last_price?.toLocaleString(undefined,{maximumFractionDigits:8}) ?? "—"}</Text>
                  <Text style={{ color: "#2563EB", fontSize: 9, fontWeight: "800" }}>{decision?.action?.toUpperCase() || "WAITING FOR ENGINE DATA"}</Text>
                </View>
              </Pressable>
              <Pressable onPress={() => openInstrument(item)} style={{ minHeight: 44, flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingHorizontal: 13, borderRadius: 22, backgroundColor: "#2563EB" }}>
                <Text style={{ color: "#FFFFFF", fontSize: 10, fontWeight: "900", letterSpacing: .5 }}>OPEN MECHANICS</Text>
                <Text style={{ color: "#FFFFFF", fontSize: 20, fontWeight: "800" }}>›</Text>
              </Pressable>
            </View>;
          })}
        </View> : <View style={styles.empty}><Text style={styles.emptyTitle}>{mode === "Archive" ? "Your Archive is empty." : mode === "Forex" ? "No forex instruments are currently listed." : "No derivatives instruments are currently listed."}</Text></View>}


      </ScrollView>

      <Modal visible={accountOpen} transparent animationType="fade" onRequestClose={() => setAccountOpen(false)}>
        <Pressable style={styles.accountShade} onPress={() => setAccountOpen(false)}><Pressable style={styles.accountSheet} onPress={(event) => event.stopPropagation()}>
          <View style={styles.accountIdentity}><View style={styles.accountAvatar}><Text style={styles.avatarText}>{(qoinUser?.displayName || qoinUser?.email || "Q").slice(0,1).toUpperCase()}</Text></View><View style={{ flex: 1 }}><Text style={styles.accountName}>{qoinUser?.displayName || (qoinUser ? "Qoin member" : "Guest")}</Text><Text style={styles.accountEmail}>{qoinUser?.email || (qoinUser ? "Signed in" : "Browse Qoin without an account")}</Text></View></View>
          {qoinUser ? <>
            <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); setProfileOpen(true); }}><Text style={styles.accountActionText}>Profile</Text></Pressable>
            <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); setNotificationsOpen(true); }}><Text style={styles.accountActionText}>Notifications {unreadNotifications ? "· " + unreadNotifications + " unread" : ""}</Text></Pressable>
            <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); void signOutQoinUser().catch((error) => Alert.alert("Sign out failed", error instanceof Error ? error.message : "Try again.")); }}><Text style={styles.accountActionText}>Sign out</Text></Pressable>
          </> : <>
            <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); pendingAccountPageRef.current = "profile"; requireAuthentication("Sign in to view and manage your Qoin profile."); }}><Text style={styles.accountActionText}>Profile</Text></Pressable>
            <Text style={styles.accountActionText}>Public research is available without signing in.</Text>
          </>}
        </Pressable></Pressable>
      </Modal>
      <Modal visible={profileOpen} transparent animationType="fade" onRequestClose={() => setProfileOpen(false)}>
        <View style={styles.modalShade}><View style={styles.profileModal}>
          <View style={styles.modalHeader}><View><Text style={styles.kicker}>YOUR ACCOUNT</Text><Text style={styles.modalTitle}>Profile</Text></View><Pressable onPress={() => setProfileOpen(false)} style={styles.close}><Text style={styles.closeText}>×</Text></Pressable></View>
          <View style={styles.profileIdentity}><View style={styles.profileAvatar}><Text style={styles.avatarText}>{(qoinUser?.displayName || qoinUser?.email || "Q").slice(0,1).toUpperCase()}</Text></View><View style={{ flex: 1 }}><Text style={styles.accountName}>{qoinUser?.displayName || "Qoin member"}</Text><Text style={styles.accountEmail}>{qoinUser?.email || ""}</Text></View></View>
          <Text style={styles.profileUidLabel}>QOIN ACCOUNT ID</Text><Text selectable style={styles.profileUid}>{qoinUser?.uid || ""}</Text>
          <View style={{marginHorizontal:14,marginBottom:12,padding:12,borderRadius:12,borderWidth:1,borderColor:"#DCE4EF",backgroundColor:"#F4F6FA",gap:9}}>
            <Text style={{color:"#2563EB",fontSize:8,fontWeight:"800",letterSpacing:1}}>DEMO PROFILE · NOT ACCOUNT DATA</Text><Text style={{color:"#1D4ED8",fontSize:13,fontWeight:"800"}}>{DEMO_PROFILE.name} · {DEMO_PROFILE.handle}</Text><Text style={{color:"#7B8494",fontSize:9,lineHeight:14}}>{DEMO_PROFILE.bio}</Text>
            <View style={{flexDirection:"row",gap:7}}>{DEMO_PROFILE.stats.map((item)=><View key={item.label} style={{flex:1,padding:8,borderRadius:8,backgroundColor:"#FFFFFF"}}><Text style={{color:"#2563EB",fontSize:15,fontWeight:"800"}}>{item.value}</Text><Text style={{color:"#7B8494",fontSize:7}}>{item.label}</Text></View>)}</View>
            <Text style={{color:"#1D4ED8",fontSize:9,fontWeight:"800"}}>Research interests</Text><Text style={{color:"#7B8494",fontSize:9,lineHeight:14}}>{DEMO_PROFILE.interests.join(" · ")}</Text>
            {DEMO_PROFILE.activity.map((item)=><View key={item.title} style={{paddingTop:7,borderTopWidth:1,borderTopColor:"#DCE4EF",gap:2}}><Text style={{color:"#2563EB",fontSize:7}}>{item.time} · SAMPLE ACTIVITY</Text><Text style={{color:"#1D4ED8",fontSize:9,fontWeight:"700"}}>{item.title}</Text><Text style={{color:"#7B8494",fontSize:8}}>{item.detail}</Text></View>)}
            <Text style={{color:"#7B8494",fontSize:8,lineHeight:13}}>{DEMO_CONTENT_NOTICE}</Text>
          </View>
          <View style={{padding:12,borderRadius:12,borderWidth:1,borderColor:"#DCE4EF",backgroundColor:"#F4F6FA",gap:8}}>
            <Text style={{color:"#2563EB",fontSize:9,fontWeight:"800",letterSpacing:1}}>ACCOUNT PREFERENCES</Text>
            <Text style={{color:"#1D4ED8",fontSize:12,fontWeight:"800"}}>Research notifications</Text>
            {notificationPreferences ? ([
              ["market_alerts","Market research updates","Changes affecting saved instruments"],
              ["security_alerts","Security alerts","Important account and access events"],
              ["system_alerts","System updates","Service availability and platform notices"],
            ] as Array<[keyof QoinNotificationPreferences,string,string]>).map(([key,label,description])=><Pressable key={key} onPress={()=>void changeNotificationPreference(key,!notificationPreferences[key])} style={{flexDirection:"row",alignItems:"center",justifyContent:"space-between",gap:10,paddingVertical:8,borderTopWidth:1,borderTopColor:"#DCE4EF"}}><View style={{flex:1,gap:2}}><Text style={{color:"#7B8494",fontSize:10,fontWeight:"700"}}>{label}</Text><Text style={{color:"#7B8494",fontSize:8}}>{description}</Text></View><Text style={{color:notificationPreferences[key]?"#2563EB":"#7B8494",fontSize:9,fontWeight:"800"}}>{notificationPreferences[key]?"ON":"OFF"}</Text></Pressable>) : <Text style={{color:"#7B8494",fontSize:9}}>{notificationPreferencesStatus}</Text>}
            {notificationPreferences ? <Text style={{color:"#7B8494",fontSize:8}}>{notificationPreferencesStatus}</Text> : null}
          </View>
          <Pressable style={styles.backtestRun} onPress={() => { setProfileOpen(false); setAccountOpen(true); }}><Text style={styles.backtestRunText}>Account options</Text></Pressable>
        </View></View>
      </Modal>
      <Modal visible={notificationsOpen} transparent animationType="slide" onRequestClose={() => setNotificationsOpen(false)}>
        <View style={styles.modalShade}><View style={styles.notificationModal}>
          <View style={styles.modalHeader}><View><Text style={styles.kicker}>LIVE ENGINE EVENTS</Text><Text style={styles.modalTitle}>Notifications</Text><Text style={styles.assetMeta}>{unreadNotifications} unread · saved history</Text></View><Pressable onPress={() => setNotificationsOpen(false)} style={styles.close}><Text style={styles.closeText}>×</Text></Pressable></View>
          <View style={styles.notificationActions}><Pressable onPress={() => { const unread = notifications.filter((item) => !item.read); const persisted = unread.every((item) => /^[a-f0-9]{24}$/i.test(item.id)); void markQoinNotificationsRead(persisted ? unread.map((item) => item.id) : undefined).catch(() => {}); setNotifications((current) => current.map((item) => ({ ...item, read: true }))); }}><Text style={styles.notificationActionText}>Mark all read</Text></Pressable></View>
          <ScrollView contentContainerStyle={styles.notificationContent}>{notifications.length ? notifications.map((item) => <View key={item.id} style={[styles.notificationItem, item.read && styles.notificationRead]}><Text style={styles.notificationMeta}>{item.kind.toUpperCase()} · {item.symbol} · {new Date(item.createdAt).toLocaleTimeString()}</Text><Text style={styles.notificationTitle}>{item.title}</Text><Text style={styles.notificationBody}>{item.body}</Text><Text style={styles.notificationPayload}>{item.details}</Text></View>) : <Text style={styles.noteCopy}>No alerts yet. Signal transitions and liquidation events from the live stream will appear here.</Text>}</ScrollView>
        </View></View>
      </Modal>
      <Modal visible={!!selected} transparent={false} animationType="slide" presentationStyle="fullScreen" onRequestClose={() => setSelected(null)}>
        {selected ? <SafeAreaView style={styles.modalShade}>{selectedMode === "live" ? <MobileMechanicsScreen decision={vector} marketState={marketState} streamStatus={streamStatus} mode={mode} symbol={selected.engineSymbol} onSwitchMode={(nextMode) => switchInstrumentMode(selected, nextMode)} onNavigateTab={(nextTab) => { setSelected(null); onNavigateTab?.(nextTab); }} /> : <View style={styles.modalCard}>
          <View style={styles.modalHeader}><View><Text style={styles.kicker}>{"BACKTEST ARENA"}</Text><Text style={styles.modalTitle}>{selected.name + " · Backtest"}</Text><Text style={styles.assetMeta}>{selected.symbol} · {selected.market}</Text></View><View style={{ flexDirection: "row", alignItems: "center", gap: 7 }}><View style={{ flexDirection: "row", gap: 4, padding: 3, borderRadius: 20, backgroundColor: "#EEF3FF" }}><Pressable accessibilityRole="button" onPress={() => switchInstrumentMode(selected, "live")} style={{ paddingVertical: 7, paddingHorizontal: 10, borderRadius: 16, backgroundColor: "transparent" }}><Text style={{ color: "#2563EB", fontSize: 9, fontWeight: "800" }}>Live</Text></Pressable><View style={{ paddingVertical: 7, paddingHorizontal: 10, borderRadius: 16, backgroundColor: "#2563EB" }}><Text style={{ color: "#FFFFFF", fontSize: 9, fontWeight: "800" }}>Backtest</Text></View></View><Pressable onPress={() => setSelected(null)} style={styles.close}><Text style={styles.closeText}>×</Text></Pressable></View></View>
          <ScrollView contentContainerStyle={styles.modalContent}>
            <View style={{ padding: 14, borderRadius: 14, borderWidth: 1, borderColor: "#DCE4EF", backgroundColor: "#FFFFFF", gap: 8 }}>
              <Text style={styles.kicker}>UNDERSTAND THIS INSTRUMENT</Text>
              <Text style={{ color: "#1D4ED8", fontSize: 12, lineHeight: 18 }}>{selected.detail || "A plain-language description has not been published in the instrument registry yet."}</Text>
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
                <View style={{ flex: 1, minWidth: 125 }}><Text style={styles.cardMetaLabel}>LATEST OBSERVED PRICE</Text><Text style={{ color: "#1D4ED8", fontSize: 12, fontWeight: "800" }}>{marketState?.last_price?.toLocaleString(undefined,{maximumFractionDigits:8}) ?? "—"}</Text></View>
                <View style={{ flex: 1, minWidth: 125 }}><Text style={styles.cardMetaLabel}>PROVIDER STATE</Text><Text style={{ color: "#1D4ED8", fontSize: 12, fontWeight: "800" }}>{selected.providerStatus || "Not reported"}</Text></View>
                <View style={{ flex: 1, minWidth: 125 }}><Text style={styles.cardMetaLabel}>LAST SOURCE EVENT</Text><Text style={{ color: "#1D4ED8", fontSize: 11 }}>{lastEvent?.ts_ms ? new Date(lastEvent.ts_ms).toLocaleString() : "Not available"}</Text></View>
              </View>
              <Text style={{ color: "#7B8494", fontSize: 9, lineHeight: 14 }}>Market observations and algorithm interpretation are separate. A research assessment is not an order or a promise of performance.</Text>
            </View>


            {selectedMode === "backtest" ? <View style={{ gap: 14 }}>
              <View style={styles.liveHeading}><Text style={styles.attentionTitle}>Backtest mechanics</Text><Text style={styles.attentionCaption}>{selectedAlgorithm?.display_name||selectedAlgorithmId} · deterministic event order · no orders</Text></View>
              <View style={styles.tracePanel}>
                <Text style={styles.attentionTitle}>How the replay progresses</Text>
                {[
                  ["01 · Historical tape", "Load stored observations for this instrument and venue, ordered by event timestamp and event ID."],
                  ["02 · Evidence reconstruction", "Rebuild the selected algorithm's event state and empirical measures from observations available up to each timestamp."],
                  ["03 · Decision evaluation", "Apply the pinned algorithm version and its own gates; record BUY, SELL and WAIT decisions."],
                  ["04 · Simulated execution", "Fill only on a strictly later eligible trade or book event. Buys use ask, sells use bid; latency and liquidity participation constrain fills."],
                  ["05 · Cost accounting", "Apply fees, slippage, market impact and recorded funding cashflows to equity and realized P/L."],
                  ["06 · Audit", "Inspect fills, pending orders, event gaps, assumptions and cost-stress scenarios. Nothing is sent to a broker."],
                ].map(([title, description]) => <View key={title} style={{gap:3}}><Text style={styles.engineValue}>{title}</Text><Text style={styles.attentionCaption}>{description}</Text></View>)}
                <Text style={styles.disclaimer}>Only persisted observations are replayed. Missing history remains missing; Qoin reports data gaps rather than fabricating candles or prices.</Text>
              </View>
              {selectedAlgorithmId==="qoin-measure-ledger-v2" ? <MobileMeasureLedgerDecisionPanel decision={vector} /> : <>
              <View style={styles.mapWrap}>
                <Svg viewBox="0 0 100 100" width="100%" height={220}>
                  <Rect x="0" y="0" width="100" height="100" fill="#FFFFFF" />
                  {Array.from({ length: 9 }, (_, i) => <Line key={"bg-v-" + i} x1={i * 12.5} y1="0" x2={i * 12.5} y2="100" stroke="#DCE4EF" strokeWidth=".4" />)}
                  {Array.from({ length: 9 }, (_, i) => <Line key={"bg-h-" + i} x1="0" y1={i * 12.5} x2="100" y2={i * 12.5} stroke="#DCE4EF" strokeWidth=".4" />)}
                  <Line x1="10" y1="8" x2="10" y2="90" stroke="#7B8494" strokeWidth=".7" /><Line x1="10" y1="90" x2="94" y2="90" stroke="#7B8494" strokeWidth=".7" />
                  {vectorPoints.length > 1 ? <Polyline points={trajectoryPoints} fill="none" stroke="#2563EB" strokeWidth="1.2" /> : null}
                  {vector?.decision_vector ? <><Line x1="10" y1="90" x2={vectorX} y2={vectorY} stroke="#2563EB" strokeWidth="1.8" /><Circle cx={vectorX} cy={vectorY} r="3.8" fill="#2563EB" stroke="#FFFFFF" strokeWidth="1.2" /></> : <SvgText x="50" y="50" fill="#7B8494" fontSize="5" textAnchor="middle">NO VECTOR YET</SvgText>}
                </Svg>
              </View>
              <Text style={styles.mapCopy}>Horizontal · bullish component. Vertical · bearish component. {vectorHistory.length} persisted decisions.</Text>
              <FeatureSpace decision={vector} />
              {vector ? <DecisionTracePanel decision={vector} /> : <Text style={styles.disclaimer}>{vectorError || "No persisted vector is available yet; the authoritative seven-force Rust engine has not emitted a decision yet."}</Text>}
              <MobileResearchLedger decision={vector} history={vectorHistory} events={rawEvents} />
              </>}
              <MobileSetLedgerPanel ledger={setLedger} status={setLedgerStatus} />
              <MobileBacktestPanel symbol={selected.engineSymbol} venue={selected.engineVenue} provider={selected.provider} algorithmId={selectedAlgorithmId} algorithmVersion={selectedAlgorithm?.version||(selectedAlgorithmId==="qoin-measure-ledger-v2"?"measure-ledger-v2":"edge-map-v1")} algorithmName={selectedAlgorithm?.display_name||selectedAlgorithmId} mode={mode} />
            </View> : selectedAlgorithmId==="qoin-measure-ledger-v2" ? <><MobileMeasureLedgerDecisionPanel decision={vector} /><MobileSetLedgerPanel ledger={setLedger} status={setLedgerStatus} /></> : mechanicsTab === "vector" ? <>
            <Text style={styles.mapTitle}>Vector space · seven engine dimensions</Text><Text style={styles.mapCopy}>2D projection of actual normalized R⁷ feature state with attention interactions.</Text>
            <Text style={styles.mapTitle}>Resultant decision space</Text><Text style={styles.mapCopy}>Persisted bullish and bearish output vector and its historical trajectory.</Text>
            <View style={styles.mapWrap}>
              <Svg viewBox="0 0 100 100" width="100%" height={270}>
                <Rect x="0" y="0" width="100" height="100" fill="#F4F6FA" />
                {Array.from({ length: 9 }, (_, i) => <Line key={`v${i}`} x1={i * 12.5} y1="0" x2={i * 12.5} y2="100" stroke="#EDF3FF" strokeWidth=".4" />)}
                {Array.from({ length: 9 }, (_, i) => <Line key={`h${i}`} x1="0" y1={i * 12.5} x2="100" y2={i * 12.5} stroke="#EDF3FF" strokeWidth=".4" />)}
                <Line x1="10" y1="8" x2="10" y2="90" stroke="#2563EB" strokeWidth=".7" /><Line x1="10" y1="90" x2="94" y2="90" stroke="#2563EB" strokeWidth=".7" />
                {vectorPoints.length > 1 ? <Polyline points={trajectoryPoints} fill="none" stroke="#2563EB" strokeWidth="1.1" /> : null}
                {vector?.decision_vector ? <><Line x1="10" y1="90" x2={vectorX} y2={vectorY} stroke="#2563EB" strokeWidth="1.8" /><Circle cx={vectorX} cy={vectorY} r="3.8" fill="#2563EB" stroke="#FFFFFF" strokeWidth="1.2" /></> : null}
                <Circle cx="10" cy="90" r="2" fill="#7D8BA1" />
              </Svg>
            </View>
            <Text style={styles.mapCopy}>Horizontal: bullish · Vertical: bearish · {vectorHistory.length} stored observations</Text>
            <View style={styles.livePanel}>
              <View style={styles.liveHeading}><Text style={styles.attentionTitle}>Live market state</Text><Text style={styles.attentionCaption}>{streamStatus}</Text></View>
              <View style={styles.liveGrid}>
                {[
                  ["Last price", marketState?.last_price?.toString() ?? "—"],
                  ["Spread (bps)", marketState?.spread_bps?.toFixed(3) ?? "—"],
                  ["Signed flow", marketState?.signed_flow?.toFixed(4) ?? "—"],
                  ["Order flow", marketState?.order_flow_imbalance?.toFixed(4) ?? "—"],
                  ["Funding", marketState?.funding_rate?.toFixed(6) ?? "—"],
                  ["Open interest", marketState?.open_interest?.toString() ?? "—"],
                  ["Liquidations", marketState?.liquidation_events?.toString() ?? "—"],
                  ["Last liquidation side", marketState?.last_liquidation_side ?? "—"],
                  ["Events", marketState?.event_count?.toString() ?? "—"],
                  ["Total trade size", marketState?.total_trade_size?.toFixed(4) ?? "—"],
                  ["Event intensity", marketState?.event_intensity?.toFixed(3) ?? "—"],
                  ["EWMA abs return", marketState?.ewma_abs_return?.toFixed(6) ?? "—"],
                  ["Last event time", marketState?.last_event_ts_ms ? new Date(marketState.last_event_ts_ms).toLocaleTimeString() : "—"],
                  ["State quality", marketState?.state_quality?.toFixed(3) ?? "—"],
                ].map(([label,value]) => <View key={label} style={styles.liveMetric}><Text style={styles.engineLabel}>{label}</Text><Text style={styles.engineValue}>{value}</Text></View>)}
              </View>
              <Text style={styles.disclaimer}>Last raw event: {lastEvent ? JSON.stringify(lastEvent) : "none received"}. Missing values mean the provider has not supplied that field.</Text>
            </View>
<FeatureSpace decision={vector} />
            {vector ? <DecisionTracePanel decision={vector} /> : null}
            <MobileResearchLedger decision={vector} history={vectorHistory} events={rawEvents} />
            <View style={styles.strategyPanel}>
              <View style={styles.liveHeading}><Text style={styles.attentionTitle}>Legacy edge map · not used by active vector engine</Text><Text style={styles.attentionCaption}>{decisionStrategy?.version || "Unavailable"}</Text></View>
              {decisionStrategy ? <>
                <View style={styles.strategyGates}>
                  {[
                    ["Angle", decisionStrategy.angular_threshold_degrees.toFixed(2) + "°"],
                    ["Magnitude", decisionStrategy.magnitude_threshold.toFixed(3)],
                    ["Max spread", decisionStrategy.max_spread_bps.toFixed(2) + " bps"],
                    ["Attention", decisionStrategy.attention_scale.toFixed(3)],
                  ].map(([label,value]) => <View key={label} style={styles.liveMetric}><Text style={styles.engineLabel}>{label}</Text><Text style={styles.engineValue}>{value}</Text></View>)}
                </View>
                {QOIN_FEATURE_NAMES.map((name) => <View key={name} style={styles.strategyWeightRow}>
                  <Text style={styles.metricLabel}>{name.replaceAll("_"," ")}</Text>
                  <View style={styles.strategyWeightValues}>
                    <Text style={styles.attentionCaption}>Bullish {decisionStrategy.bullish_weights[name]?.toFixed(3) ?? "—"}</Text>
                    <Text style={styles.attentionCaption}>Bearish {decisionStrategy.bearish_weights[name]?.toFixed(3) ?? "—"}</Text>
                    <Text style={styles.attentionCaption}>Scale {decisionStrategy.feature_scales[name]?.toFixed(3) ?? "—"}</Text>
                  </View>
                </View>)}
                <Text style={styles.disclaimer}>Legacy edge-map status: {decisionStrategy.status}. The seven-force engine uses its own versioned configuration. Last update: {new Date(decisionStrategy.updated_at_ms).toLocaleString()}.</Text>
              </> : <Text style={styles.disclaimer}>The legacy edge-map compatibility settings could not be loaded.</Text>}
            </View>
            {vectorLoading ? <Text style={styles.disclaimer}>Loading the latest persisted engine vector…</Text> : vector ? (
              <>
                <View style={styles.engineMetrics}>
                  <View><Text style={styles.engineLabel}>Decision</Text><Text style={styles.engineValue}>{vector.action?.toUpperCase() || "WAIT"}</Text></View>
                  <View><Text style={styles.engineLabel}>Magnitude</Text><Text style={styles.engineValue}>{vector.magnitude?.toFixed(3) ?? "—"}</Text></View>
                  <View><Text style={styles.engineLabel}>Angle</Text><Text style={styles.engineValue}>{vector.angle_radians?.toFixed(3) ?? "—"} rad</Text></View>
                  <View><Text style={styles.engineLabel}>Strategy</Text><Text style={styles.engineValue}>{vector.strategy_version || "—"}</Text></View>
                  <View><Text style={styles.engineLabel}>Bullish component</Text><Text style={styles.engineValue}>{vector.decision_vector?.[0].toFixed(3) ?? "—"}</Text></View>
                  <View><Text style={styles.engineLabel}>Bearish component</Text><Text style={styles.engineValue}>{vector.decision_vector?.[1].toFixed(3) ?? "—"}</Text></View>
                </View>
                {QOIN_FEATURE_NAMES.map((name, index) => {
                  const raw = vector.features?.[name];
                  const attended = vector.attended_features?.[index];
                  const weights = vector.attention?.[index] ?? [];
                  const strongest = weights.length ? weights.indexOf(Math.max(...weights)) : -1;
                  return <View key={name} style={styles.metric}>
                    <Text style={styles.metricLabel}>{name.replaceAll("_", " ")}</Text>
                    <Text style={styles.metricValue}>{raw?.toFixed(3) ?? "—"} → {attended?.toFixed(3) ?? "—"}</Text>
                    {strongest >= 0 ? <Text style={styles.attentionHint}>Strongest attention: {QOIN_FEATURE_NAMES[strongest]} ({weights[strongest].toFixed(2)})</Text> : null}
                  </View>;
                })}
                <View style={styles.contributionPanel}>
                  <View style={styles.attentionHeader}><Text style={styles.attentionTitle}>Feature contribution ledger</Text><Text style={styles.attentionCaption}>Directional weight × attended force</Text></View>
                  <Text style={styles.disclaimer}>OFI × |OI change| interaction: {vector.interaction_contribution?.toFixed(5) ?? "—"}</Text>
                  {QOIN_FEATURE_NAMES.map((name,index) => {
                    const attended = vector.attended_features?.[index] ?? 0;
                    const trace = vector.feature_trace?.find((item) => item.name === name);
                    const bullishWeight = trace?.bullish_weight;
                    const bearishWeight = trace?.bearish_weight;
                    return <View key={name} style={styles.contributionRow}>
                      <Text style={styles.metricLabel}>{name.replaceAll("_"," ")}</Text>
                      <View style={styles.strategyWeightValues}>
                        <Text style={styles.attentionCaption}>{bullishWeight == null ? "Bullish weight unavailable" : "Bull " + bullishWeight.toFixed(3) + " × " + attended.toFixed(3) + " = " + (bullishWeight*attended).toFixed(4)}</Text>
                        <Text style={styles.attentionCaption}>{bearishWeight == null ? "Bearish weight unavailable" : "Bear " + bearishWeight.toFixed(3) + " × " + attended.toFixed(3) + " = " + (bearishWeight*attended).toFixed(4)}</Text>
                      </View>
                    </View>;
                  })}
                  <Text style={styles.disclaimer}>Directional feature terms and the OFI × absolute OI-change interaction are shown separately before score clipping. The actual decision vector remains authoritative.</Text>
                </View>
                <View style={styles.attentionPanel}>
                  <View style={styles.attentionHeader}><Text style={styles.attentionTitle}>Attention matrix</Text><Text style={styles.attentionCaption}>Row → column weights</Text></View>
                  <View style={styles.attentionRow}>
                    <Text style={styles.attentionRowLabel} />
                    {QOIN_FEATURE_SHORT_NAMES.map((name) => <Text key={`head-${name}`} style={styles.attentionAxis}>{name}</Text>)}
                  </View>
                  {QOIN_FEATURE_NAMES.map((rowName, rowIndex) => (
                    <View key={rowName} style={styles.attentionRow}>
                      <Text style={styles.attentionRowLabel}>{QOIN_FEATURE_SHORT_NAMES[rowIndex]}</Text>
                      {QOIN_FEATURE_NAMES.map((columnName, columnIndex) => {
                        const weight = vector.attention?.[rowIndex]?.[columnIndex] ?? 0;
                        return <View key={columnName} style={[styles.attentionCell, { backgroundColor: `rgba(104, 169, 255, ${0.08 + weight * 0.82})` }]}>
                          <Text style={[styles.attentionValue, { color: "#1D4ED8" }]}>{weight.toFixed(2)}</Text>
                        </View>;
                      })}
                    </View>
                  ))}
                </View>
                <Text style={styles.disclaimer}>{vector.reason || "Engine research output. Not an order or a profitability claim."}</Text>
              </>
            ) : <Text style={styles.disclaimer}>{vectorError || "No persisted engine vector is available for this symbol yet."}</Text>}
            <View style={styles.rawTape}>
              <Pressable style={styles.rawTapeToggle} onPress={() => setShowRawEvents((value) => !value)}>
                <Text style={styles.attentionTitle}>Raw event tape · {rawEvents.length} observations</Text><Text style={styles.attentionCaption}>{showRawEvents ? "Hide" : "Show"}</Text>
              </Pressable>
              {showRawEvents ? rawEvents.slice(0,1000).map((event) => <View key={event.event_id} style={styles.rawEvent}>
                <Text style={styles.newsMeta}>{event.event_type.toUpperCase()} · {new Date(event.ts_ms).toLocaleTimeString()} · {event.venue}</Text>
                <Text style={styles.newsHeadline}>{JSON.stringify(event)}</Text>
              </View>) : null}
            </View>
            <Text style={styles.disclaimer}>The plotted arrow is the persisted research decision vector. Feature inputs and attention links are shown above. This is not an order or a profitability claim.</Text>
            </> : <View style={styles.mechanicsSetView}>
              <MobileSetLedgerPanel ledger={setLedger} status={setLedgerStatus} />
              <MobileResearchLedger decision={vector} history={vectorHistory} events={rawEvents} />
              <View style={styles.rawTape}>
                <Pressable style={styles.rawTapeToggle} onPress={() => setShowRawEvents((value) => !value)}>
                  <Text style={styles.attentionTitle}>Persisted source-event tape · {rawEvents.length} observations</Text><Text style={styles.attentionCaption}>{showRawEvents ? "Hide" : "Show"}</Text>
                </Pressable>
                {showRawEvents ? rawEvents.slice(0,1000).map((event) => <View key={event.event_id} style={styles.rawEvent}>
                  <Text style={styles.newsMeta}>{event.event_type.toUpperCase()} · {new Date(event.ts_ms).toLocaleTimeString()} · {event.venue}</Text>
                  <Text style={styles.newsHeadline}>{JSON.stringify(event)}</Text>
                </View>) : null}
              </View>
            </View>}
            <DemoMechanicsChatLibrary />
          </ScrollView>
          <View style={styles.modalActions}><Pressable style={styles.closeAction} onPress={() => setSelected(null)}><Text style={styles.closeActionText}>Close</Text></Pressable><Pressable style={styles.saveAction} onPress={() => toggle(selected.symbol)}><Text style={styles.saveActionText}>{selected.archived ? "Remove from archive" : "Add to archive"}</Text></Pressable></View>
        </View>}</SafeAreaView> : null}
      </Modal>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  tracePanel: { gap: 10, padding: 13, borderRadius: 16, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  mechanicsTabs: { flexDirection: "row", gap: 6, padding: 6, marginBottom: 12, borderRadius: 13, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  mechanicsTab: { flex: 1, minHeight: 36, alignItems: "center", justifyContent: "center", borderRadius: 9 },
  mechanicsTabActive: { backgroundColor: "transparent" },
  mechanicsTabText: { color: "#7B8494", fontSize: 10, fontWeight: "700" },
  mechanicsTabTextActive: { color: "#2563EB" },
  mechanicsSetView: { gap: 13 },
  setOverlap: { flexDirection: "row", alignItems: "center", gap: 7, padding: 12, borderRadius: 11, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  setVenn: { alignItems: "center", gap: 5, padding: 10, borderRadius: 11, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  setVennUnion: { flexDirection: "row", alignItems: "center", gap: 8 },
  setOverlapSide: { flex: 1, alignItems: "center", gap: 4 },
  setOverlapMiddle: { flex: 1.1, alignItems: "center", gap: 4, paddingHorizontal: 6, borderLeftWidth: 1, borderRightWidth: 1, borderColor: "transparent" },
  setOverlapCount: { color: "#2563EB", fontSize: 18, fontWeight: "800" },
  vectorOutputBridge: { flexDirection: "row", gap: 10, padding: 12, borderRadius: 11, backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent" },
  mobileBacktest: { gap: 11, padding: 13, borderRadius: 15, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  backtestInputs: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  backtestInputWrap: { flexGrow: 1, flexBasis: "30%", minWidth: 85, gap: 5 },
  backtestInput: { borderWidth: 1, borderColor: "#DCE4EF", borderRadius: 9, paddingHorizontal: 9, paddingVertical: 7, color: "#1D4ED8", backgroundColor: "#F4F6FA", fontSize: 12 },
  backtestRun: { alignItems: "center", paddingVertical: 11, borderRadius: 22, backgroundColor: "#2563EB" },
  backtestDisabled: { opacity: 0.55 },
  backtestRunText: { color: "#FFFFFF", fontWeight: "800", fontSize: 11 },
  backtestMetrics: { flexDirection: "row", flexWrap: "wrap", gap: 7 },
  backtestMetric: { width: "48%", gap: 4, padding: 9, borderRadius: 9, backgroundColor: "transparent" },
  backtestFill: { paddingVertical: 8, borderBottomWidth: 0, borderBottomColor: "transparent", gap: 4 },
  traceSource: { gap: 4, padding: 10, borderRadius: 10, backgroundColor: "transparent" },
  traceValue: { color: "#1D4ED8", fontSize: 10, fontWeight: "700" },
  traceTableRow: { flexDirection: "row", borderBottomWidth: 0, borderBottomColor: "transparent" },
  traceCell: { width: 104, paddingHorizontal: 7, paddingVertical: 8, color: "#7B8494", fontSize: 8 },
  traceHead: { color: "#1D4ED8", fontWeight: "800", backgroundColor: "transparent" },
  traceGateGrid: { flexDirection: "row", flexWrap: "wrap", gap: 7 },
  traceGate: { width: "48%", gap: 4, padding: 9, borderRadius: 9, backgroundColor: "transparent" },
  traceSubhead: { color: "#1D4ED8", fontSize: 10, fontWeight: "800", marginTop: 5 },
  traceJson: { color: "#7B8494", backgroundColor: "transparent", padding: 9, borderRadius: 9, fontSize: 8, lineHeight: 12 },

  screen: { flex: 1, backgroundColor: "#FFFFFF" },
  topActions: { flexDirection: "row", alignItems: "center", gap: 10 },
  notificationButton: { width: 32, height: 32, borderRadius: 16, backgroundColor: "transparent", alignItems: "center", justifyContent: "center" },
  notificationGlyph: { color: "#2563EB", fontSize: 18 },
  notificationBadge: { position: "absolute", right: -5, top: -5, minWidth: 16, height: 16, paddingHorizontal: 3, borderRadius: 8, backgroundColor: "#2563EB", alignItems: "center", justifyContent: "center" },
  notificationBadgeText: { color: "#FFFFFF", fontSize: 7, fontWeight: "800" },
  notificationModal: { maxHeight: "88%", backgroundColor: "#FFFFFF", borderTopLeftRadius: 16, borderTopRightRadius: 16, overflow: "hidden" },
  notificationActions: { flexDirection: "row", justifyContent: "flex-end", gap: 18, paddingHorizontal: 18, paddingVertical: 10, borderBottomWidth: 0, borderBottomColor: "transparent" },
  notificationActionText: { color: "#2563EB", fontSize: 10, fontWeight: "700" },
  notificationContent: { padding: 14 },
  notificationItem: { paddingVertical: 12, borderBottomWidth: 0, borderBottomColor: "transparent" },
  notificationRead: { opacity: 0.6 },
  notificationMeta: { color: "#7B8494", fontSize: 8, fontWeight: "800" },
  notificationTitle: { color: "#1D4ED8", fontSize: 11, fontWeight: "800", marginTop: 6 },
  notificationBody: { color: "#7B8494", fontSize: 9, lineHeight: 14, marginTop: 4 },
  notificationPayload: { color: "#7B8494", fontSize: 7, lineHeight: 11, marginTop: 7 },

  content: { paddingHorizontal: 12, paddingTop: 48, paddingBottom: 88 },
  topline: { position: "absolute", top: 0, left: 0, right: 0, zIndex: 12, height: 48, paddingHorizontal: 17, flexDirection: "row", alignItems: "center", justifyContent: "space-between", backgroundColor: "#FFFFFF" },
  marketStrip: { position: "absolute", top: 60, left: 0, right: 0, zIndex: 11, height: 42, justifyContent: "center", backgroundColor: "#F4F6FA" },
  marketStripContent: { paddingHorizontal: 17, alignItems: "center", gap: 8 },
  marketChip: { minHeight: 30, justifyContent: "center", paddingHorizontal: 6, paddingVertical: 4, borderBottomWidth: 1.5, borderBottomColor: "transparent", borderRadius: 0, backgroundColor: "transparent" },
  marketChipActive: { borderBottomColor: "#2563EB", backgroundColor: "transparent" },
  marketChipText: { color: "#7B8494", fontSize: 10, fontWeight: "500" },
  marketChipTextActive: { color: "#2563EB" },
  brand: { color: "#2563EB", fontSize: 15, fontWeight: "700", letterSpacing: -0.3 },
  avatar: { width: 28, height: 28, borderRadius: 14, backgroundColor: "#FFFFFF", alignItems: "center", justifyContent: "center" },
  avatarText: { color: "#2563EB", fontWeight: "800" },
  avatarImage: { width: 28, height: 28, borderRadius: 14 },
  accountShade: { flex: 1, justifyContent: "flex-start", alignItems: "flex-end", paddingTop: 58, paddingHorizontal: 16, backgroundColor: "rgba(100,116,139,0.16)" },
  accountSheet: { width: 270, padding: 12, borderRadius: 12, backgroundColor: "#FFFFFF" },
  accountIdentity: { flexDirection: "row", alignItems: "center", gap: 10, padding: 9, marginBottom: 4 },
  accountAvatar: { width: 38, height: 38, borderRadius: 19, backgroundColor: "#FFFFFF", alignItems: "center", justifyContent: "center", overflow: "hidden" },
  accountAvatarImage: { width: 38, height: 38, borderRadius: 19 },
  accountName: { color: "#1D4ED8", fontSize: 12, fontWeight: "800" },
  accountEmail: { color: "#7B8494", fontSize: 9, marginTop: 3 },
  accountAction: { paddingVertical: 12, paddingHorizontal: 10, borderRadius: 11 },
  accountActionText: { color: "#7B8494", fontSize: 11, fontWeight: "600" },
  profileModal: { width: "100%", paddingBottom: 20, borderTopLeftRadius: 21, borderTopRightRadius: 21, backgroundColor: "#FFFFFF", overflow: "hidden" },
  profileIdentity: { flexDirection: "row", alignItems: "center", gap: 11, paddingHorizontal: 18, paddingVertical: 16 },
  profileAvatar: { width: 44, height: 44, borderRadius: 22, backgroundColor: "#FFFFFF", alignItems: "center", justifyContent: "center", overflow: "hidden" },
  profileUidLabel: { color: "#7B8494", fontSize: 8, fontWeight: "800", letterSpacing: 1, paddingHorizontal: 18, marginTop: 8 },
  profileUid: { color: "#7B8494", fontSize: 9, paddingHorizontal: 18, paddingTop: 6, paddingBottom: 15 },
  hero: { paddingTop: 24, paddingBottom: 25 },
  kicker: { color: "#2563EB", fontSize: 9, fontWeight: "800", letterSpacing: 1.5, marginBottom: 7 },
  heroTitle: { color: "#1D4ED8", fontSize: 42, lineHeight: 46, fontWeight: "800", letterSpacing: -1.7 },
  blue: { color: "#2563EB" },
  heroCopy: { color: "#7B8494", fontSize: 12, lineHeight: 18, marginTop: 10, maxWidth: 300 },
  headingRow: { flexDirection: "row", alignItems: "flex-end", justifyContent: "space-between", marginBottom: 16 },
  heading: { color: "#1D4ED8", fontSize: 24, fontWeight: "800", letterSpacing: -.5 },
  subheading: { color: "#7B8494", fontSize: 10, marginTop: 4 },
  count: { color: "#7B8494", fontSize: 8, fontWeight: "800", letterSpacing: 1 },
  exchangePicker: { marginBottom: 12, padding: 11, borderWidth: 0, borderRadius: 12, backgroundColor: "#FFFFFF", gap: 7 },
  exchangeChips: { flexDirection: "row", gap: 6, paddingVertical: 4 },
  exchangeChip: { paddingHorizontal: 10, paddingVertical: 7, borderWidth: 1, borderColor: "#DCE4EF", borderRadius: 18, backgroundColor: "#F4F6FA" },
  exchangeChipActive: { borderColor: "#2563EB", backgroundColor: "#FFFFFF" },
  exchangeChipText: { color: "#7B8494", fontSize: 9, fontWeight: "600" },
  exchangeChipTextActive: { color: "#2563EB" },
  exchangeReset: { alignSelf: "flex-end", color: "#2563EB", fontSize: 9, fontWeight: "700", paddingVertical: 3 },
  search: { height: 42, flexDirection: "row", alignItems: "center", borderWidth: 0, borderColor: "transparent", borderRadius: 8, backgroundColor: "#FFFFFF", paddingHorizontal: 12, marginBottom: 12 },
  searchIcon: { color: "#7B8494", fontSize: 21, marginRight: 8 },
  searchInput: { flex: 1, color: "#1D4ED8", fontSize: 12, paddingVertical: 0 },
  filters: { flexDirection: "row", flexWrap: "wrap", gap: 7, marginBottom: 14 },
  filter: { borderWidth: 0, borderColor: "transparent", borderRadius: 18, paddingVertical: 6, paddingHorizontal: 11, backgroundColor: "#FFFFFF" },
  filterActive: { borderColor: "transparent", backgroundColor: "#FFFFFF" },
  filterText: { color: "#7B8494", fontSize: 10, fontWeight: "600" },
  filterTextActive: { color: "#2563EB" },
  coverageSection: { marginTop: 8, marginBottom: 18, paddingTop: 15, borderTopWidth: 0, borderTopColor: "transparent", borderBottomWidth: 0, borderBottomColor: "transparent", paddingBottom: 14 },
  coverageHeading: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8, marginBottom: 11 },
  coverageHeadingCopy: { flex: 1 },
  coverageSubheading: { color: "#7B8494", fontSize: 9, lineHeight: 14, marginTop: 3 },
  coverageStatus: { color: "#2563EB", backgroundColor: "#FFFFFF", borderRadius: 14, overflow: "hidden", paddingHorizontal: 8, paddingVertical: 5, fontSize: 8, fontWeight: "800" },
  coverageCard: { padding: 12, backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 12, marginBottom: 8 },
  coverageCardTop: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  coverageName: { color: "#1D4ED8", fontSize: 12, fontWeight: "800" },
  coverageTag: { color: "#7B8494", fontSize: 8, textTransform: "uppercase" },
  coveragePrimary: { color: "#2563EB", fontSize: 23, fontWeight: "800", marginVertical: 8 },
  coverageUnit: { color: "#7B8494", fontSize: 9, fontWeight: "500" },
  coverageLine: { color: "#7B8494", fontSize: 9, lineHeight: 14, marginTop: 4 },
  coverageNote: { color: "#7B8494", fontSize: 9, lineHeight: 14, marginTop: 8 },
  coverageDisclaimer: { color: "#7B8494", fontSize: 9, lineHeight: 14, marginTop: 5 },
  card: { padding: 14, backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 8, marginBottom: 9, shadowColor: "#000", shadowOpacity: 0, shadowRadius: 0, shadowOffset: { width: 0, height: 0 }, elevation: 0 },
  cardMain: { flexDirection: "row", alignItems: "center" },
  assetMark: { width: 37, height: 37, borderRadius: 12, alignItems: "center", justifyContent: "center" },
  assetMarkText: { color: "#FFFFFF", fontWeight: "800", fontSize: 15 },
  assetCopy: { flex: 1, marginLeft: 11 },
  assetName: { color: "#1D4ED8", fontSize: 13, fontWeight: "700" },
  assetMeta: { color: "#7B8494", fontSize: 10, marginTop: 4 },
  arrow: { color: "#7B8494", fontSize: 17 },
  detail: { color: "#7B8494", fontSize: 10, marginTop: 12 },
  providerLine: { color: "#7B8494", fontSize: 8, marginTop: 4 },
  cardLiveRow: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", marginTop: 8 },
  cardLivePrice: { color: "#1D4ED8", fontSize: 12, fontWeight: "700", fontVariant: ["tabular-nums"] },
  cardLiveDecision: { color: "#2563EB", fontSize: 8, fontWeight: "800" },
  addButton: { marginTop: 12, alignSelf: "flex-start", paddingVertical: 5 },
  addText: { color: "#2563EB", fontSize: 10, fontWeight: "700" },
  empty: { padding: 28, borderWidth: 0, borderStyle: "dashed", borderColor: "transparent", borderRadius: 14, alignItems: "center" },
  emptyTitle: { color: "#1D4ED8", fontSize: 13, fontWeight: "700" },
  emptyCopy: { color: "#7B8494", fontSize: 10, textAlign: "center", marginTop: 6 },
  note: { marginTop: 15, padding: 14, borderWidth: 0, borderColor: "transparent", borderRadius: 12, backgroundColor: "transparent" },
  newsSection: { marginTop: 23, paddingTop: 18, borderTopWidth: 0, borderTopColor: "transparent" },
  macroSection: { marginTop: 20, paddingTop: 17, borderTopWidth: 0, borderTopColor: "transparent" },
  macroItem: { padding: 11, borderWidth: 0, borderColor: "transparent", borderRadius: 10, backgroundColor: "transparent", marginBottom: 7 },
  macroValues: { flexDirection: "row", flexWrap: "wrap", justifyContent: "space-between", gap: 8, marginTop: 7 },
  newsTitle: { color: "#1D4ED8", fontSize: 19, fontWeight: "800", marginBottom: 5 },
  newsItem: { padding: 12, backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 11, marginBottom: 8 },
  newsMeta: { color: "#7B8494", fontSize: 8 },
  newsHeadline: { color: "#1D4ED8", fontSize: 12, fontWeight: "700", lineHeight: 17, marginTop: 7 },
  newsSummary: { color: "#7B8494", fontSize: 10, lineHeight: 15, marginTop: 5 },
  noteTitle: { color: "#7B8494", fontSize: 11, fontWeight: "700" },
  noteCopy: { color: "#7B8494", fontSize: 10, lineHeight: 15, marginTop: 5 },
  footer: { color: "#7B8494", fontSize: 8, fontWeight: "700", letterSpacing: 1, textAlign: "center", marginTop: 25 },
  modalShade: { flex: 1, justifyContent: "flex-start", backgroundColor: "transparent" },
  modalCard: { flex: 1, width: "100%", height: "100%", maxHeight: "100%", backgroundColor: "transparent", borderRadius: 0, overflow: "hidden" },
  modalHeader: { flexDirection: "row", justifyContent: "space-between", alignItems: "flex-start", padding: 19, borderBottomWidth: 0, borderBottomColor: "transparent" },
  modalTitle: { color: "#1D4ED8", fontSize: 22, fontWeight: "800" },
  close: { width: 31, height: 31, borderRadius: 16, backgroundColor: "#FFFFFF", alignItems: "center", justifyContent: "center" },
  closeText: { color: "#7B8494", fontSize: 20 },
  modalContent: { paddingHorizontal: 18, paddingTop: 15, paddingBottom: 18 },
  mapTitle: { color: "#7B8494", fontSize: 12, fontWeight: "700" },
  mapCopy: { color: "#7B8494", fontSize: 10, marginTop: 4 },
  mapWrap: { width: "100%", marginTop: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 12, overflow: "hidden" },
  legend: { flexDirection: "row", flexWrap: "wrap", justifyContent: "center", gap: 12, marginVertical: 14 },
  legendItem: { flexDirection: "row", alignItems: "center", gap: 5 },
  legendDot: { width: 7, height: 7, borderRadius: 4 },
  legendText: { color: "#7B8494", fontSize: 9 },
  metric: { flexDirection: "row", justifyContent: "space-between", paddingVertical: 9, borderBottomWidth: 0, borderBottomColor: "transparent" },
  metricLabel: { color: "#7B8494", fontSize: 10, textTransform: "capitalize" },
  metricValue: { color: "#7B8494", fontSize: 10, fontWeight: "700" },
  engineMetrics: { flexDirection: "row", flexWrap: "wrap", gap: 9, marginVertical: 12 },
  engineLabel: { color: "#7B8494", fontSize: 8, textTransform: "uppercase", letterSpacing: .5 },
  engineValue: { color: "#1D4ED8", fontSize: 12, fontWeight: "700", marginTop: 4 },
  attentionHint: { color: "#7B8494", fontSize: 8, marginTop: 5 },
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
  attentionTitle: { color: "#7B8494", fontSize: 10, fontWeight: "700" },
  attentionCaption: { color: "#7B8494", fontSize: 8 },
  attentionRow: { flexDirection: "row", alignItems: "center", gap: 3, marginBottom: 3 },
  attentionRowLabel: { width: 36, color: "#7B8494", fontSize: 8, fontWeight: "700" },
  attentionAxis: { flex: 1, color: "#7B8494", fontSize: 7, fontWeight: "700", textAlign: "center" },
  attentionCell: { flex: 1, minWidth: 0, height: 25, borderRadius: 4, alignItems: "center", justifyContent: "center" },
  attentionValue: { fontSize: 8, fontVariant: ["tabular-nums"] },
  disclaimer: { color: "#7B8494", fontSize: 9, lineHeight: 14, padding: 11, backgroundColor: "transparent", borderRadius: 9, marginTop: 15 },
  modalActions: { flexDirection: "row", justifyContent: "flex-end", gap: 8, padding: 14, borderTopWidth: 0, borderTopColor: "transparent" },
  closeAction: { paddingVertical: 10, paddingHorizontal: 14, borderRadius: 9, backgroundColor: "#F4F6FA" },
  closeActionText: { color: "#7B8494", fontSize: 11, fontWeight: "700" },
  saveAction: { paddingVertical: 10, paddingHorizontal: 14, borderRadius: 9, backgroundColor: "#2563EB" },
  saveActionText: { color: "#FFFFFF", fontSize: 11, fontWeight: "700" },

  cardMetaRow: { flexDirection: "row", flexWrap: "wrap", gap: 5, marginLeft: 48, marginTop: 9, marginBottom: 9 },
  cardMetaChip: { overflow: "hidden", color: "#7B8494", backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 12, paddingHorizontal: 7, paddingVertical: 4, fontSize: 7, fontWeight: "800", letterSpacing: 0.3 },
  cardMetaLive: { color: "#2563EB", borderColor: "transparent", backgroundColor: "transparent" },
  cardPager: { flexDirection: "row", minHeight: 90, gap: 10, padding: 10, borderRadius: 13, borderWidth: 0, borderColor: "transparent", backgroundColor: "transparent" },
  cardPagerPrimary: { flex: 1, justifyContent: "center", gap: 5, minWidth: 0 },
  cardKicker: { color: "#7B8494", fontSize: 7, fontWeight: "800", letterSpacing: 1 },
  cardPagerValue: { color: "#1D4ED8", fontSize: 18, fontWeight: "800", fontVariant: ["tabular-nums"] },
  cardPagerStatus: { color: "#2563EB", fontSize: 7, fontWeight: "900", letterSpacing: 0.8 },
  cardPagerNegative: { color: "#7B8494" },
  cardPagerSecondary: { width: "39%", justifyContent: "center", gap: 4, paddingLeft: 9, borderLeftWidth: 0, borderLeftColor: "transparent" },
  cardMetaLabel: { color: "#7B8494", fontSize: 7, fontWeight: "800" },
  cardMetaValue: { color: "#7B8494", fontSize: 9, fontWeight: "700" },
  cardPagerReason: { flex: 1, justifyContent: "center", gap: 5, minWidth: 0, paddingLeft: 9, borderLeftWidth: 0, borderLeftColor: "transparent" },
  cardReasonText: { color: "#7B8494", fontSize: 8, lineHeight: 12 },
  cardPagerFooter: { flexDirection: "row", alignItems: "center", gap: 8, marginLeft: 48, marginTop: 8 },
  cardPagerDots: { flexDirection: "row", alignItems: "center", gap: 5 },
  cardPagerDot: { width: 6, height: 6, borderRadius: 4, backgroundColor: "#DCE4EF" },
  cardPagerDotActive: { width: 18, backgroundColor: "#2563EB" },
  cardSwipeHint: { color: "#7B8494", fontSize: 7, fontWeight: "800", letterSpacing: 1 },


  instrumentList: { width: "100%", gap: 0 },
  instrumentListRow: { flexDirection: "column", justifyContent: "space-between", minWidth: 0, overflow: "hidden" },
  instrumentListMain: { flex: 1, flexDirection: "row", alignItems: "center", minWidth: 0, gap: 10 },
  instrumentListCopy: { flex: 1, minWidth: 0, gap: 3 },
  instrumentListValue: { minWidth: 76, alignItems: "flex-end", gap: 3 },
  listAdd: { width: 28, height: 28, alignItems: "center", justifyContent: "center", marginLeft: 8 },
  
});
