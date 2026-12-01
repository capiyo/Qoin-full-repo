import { MultiHorizonPanel } from "../components/MultiHorizonPanel";
import { DEMO_ARCHIVE, DEMO_EXPLORE, DEMO_MECHANICS_CHATS, DEMO_PROFILE, DEMO_CONTENT_NOTICE } from "@qoin/core";
import { InvestmentPlanPanel } from "../components/InvestmentPlanPanel";
import React, { useEffect, useMemo, useRef, useState } from "react";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { Alert, Image } from "react-native";
import * as ImagePicker from "expo-image-picker";
import type { User } from "firebase/auth";
import { Linking, Modal, Pressable, ScrollView, StyleSheet, Text as NativeText, type TextProps, TextInput as NativeTextInput, type TextInputProps, View } from "react-native";
import Svg, { Circle, Line, Polygon, Polyline, Rect, Text as SvgText } from "react-native-svg";
import { SafeAreaView } from "react-native-safe-area-context";
import { subscribeQoinAuth, signOutQoinUser, uploadQoinAvatar, getQoinArchivedSymbols, saveQoinArchivedSymbols, getQoinBrokerSelections, saveQoinBrokerSelections, getQoinBrokerReadiness, getQoinNotifications, getQoinNotificationPreferences, updateQoinNotificationPreferences, recordQoinNotification, markQoinNotificationsRead, getQoinMarketVector, getQoinAlgorithmDecision, getInstrumentVector, getQoinAlgorithmSelections, saveQoinAlgorithmSelection, getQoinMarketState, getInstrumentVectorHistory, getQoinEvents, getQoinSetLedger, getQoinCalendar, getQoinInstruments, getQoinNews, getQoinStrategy, getQoinAlgorithmCatalogue, getQoinBrokerCatalogue, runQoinBacktest, getQoinInvestmentPlan, saveQoinInvestmentPlan, getQoinOperatingCycle, configureQoinOperatingCycle, startQoinOperatingCycle, stopQoinOperatingCycle, getQoinPaperSession, type QoinOperatingCycleConfig, type QoinOperatingCycleSnapshot, type QoinPaperSessionSnapshot, subscribeQoinStream, QOIN_FEATURE_NAMES, type QoinAlgorithmCatalogue, type QoinBacktestResult, type QoinVectorDecision, type QoinVectorHistory, type QoinMarketState, type QoinNewsItem, type QoinInstrument, type QoinStreamUpdate, type QoinMacroEvent, type QoinMarketEvent, type QoinSetLedger, type QoinMarketVectorResponse, type QoinStrategy, type QoinNotificationPreferences } from "@qoin/core";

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

type Props = { mode: "Archive" | "Explore"; onAuthRequested: () => void; onHeaderVisibilityChange?: (visible: boolean) => void };

function Text(props: TextProps) {
  const flattened = StyleSheet.flatten(props.style);
  const weight = flattened?.fontWeight;
  const fontFamily = flattened?.fontFamily ?? (weight === "700" || weight === "800" || weight === "900" || weight === "bold" ? "DMSans_700Bold" : weight === "500" || weight === "600" ? "DMSans_500Medium" : "DMSans_400Regular");
  return <NativeText {...props} style={[{ fontFamily }, props.style]} />;
}

function TextInput(props: TextInputProps) {
  return <NativeTextInput {...props} selectionColor={props.selectionColor ?? "#9DE4B0"} style={[{ fontFamily: "DMSans_400Regular" }, props.style]} />;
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
function explainQoinFeature(name: string): string {
  return QOIN_FEATURE_EXPLANATIONS[name] || name.replaceAll("_", " ");
}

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
      {[14,24,34].map((radius) => <Polygon key={radius} points={labels.map((_,i) => { const a=-Math.PI/2+i*Math.PI*2/labels.length; return (50+Math.cos(a)*radius)+","+(50+Math.sin(a)*radius); }).join(" ")} fill="none" stroke="#315A3D" strokeWidth=".5" />)}
      {labels.map((label,i) => { const a=-Math.PI/2+i*Math.PI*2/labels.length; return <React.Fragment key={label}><Line x1="50" y1="50" x2={50+Math.cos(a)*35} y2={50+Math.sin(a)*35} stroke="#315A3D" strokeWidth=".5" /><SvgText x={50+Math.cos(a)*43} y={50+Math.sin(a)*43} fill="#7F8DA1" fontSize="4.5" textAnchor="middle">{label}</SvgText></React.Fragment>; })}
      {completeProfile ? <Polygon points={coordinates.join(" ")} fill="#9DE4B0" fillOpacity=".16" stroke="#9DE4B0" strokeWidth="1.2" /> : <SvgText x="50" y="52" fill="#7D8BA1" fontSize="5" textAnchor="middle">{decision ? "INCOMPLETE INPUTS" : "NO FEATURE VECTOR"}</SvgText>}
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


function MobileVectorSpaceMechanics({ decision, marketState, lastEvent, marketVector, history }: { decision: QoinVectorDecision | null; marketState: QoinMarketState | null; lastEvent: QoinStreamUpdate["event"] | null; marketVector: QoinMarketVectorResponse | null; history: QoinVectorHistory[] }) {
  const names = QOIN_FEATURE_NAMES;
  const raw = names.map((name) => decision?.features?.[name]);
  const attended = names.map((_, index) => decision?.attended_features?.[index]);
  const directions = names.map((_, index) => -Math.PI / 2 + index * Math.PI * 2 / names.length);
  const endpoints = attended.map((value, index) => value == null ? null : ({
    x: 50 + Math.cos(directions[index]) * Math.max(-1, Math.min(1, value / 3)) * 34,
    y: 50 - Math.sin(directions[index]) * Math.max(-1, Math.min(1, value / 3)) * 34,
  }));
  const attention = decision?.attention ?? [];
  const links = names.flatMap((_, from) => names.map((__, to) => ({ from, to, weight: attention[from]?.[to] ?? 0 })).filter((link) => link.from !== link.to && link.weight >= 0.18 && endpoints[link.from] !== null && endpoints[link.to] !== null))
    .sort((a, b) => b.weight - a.weight).slice(0, 12);
  const colors = ["#9DE4B0","#64C69B","#D9A65D","#B69AE8","#DB7E85","#72C6CF","#E2B86A"];
  const output = decision?.decision_vector;
  const attentionCount = decision?.attention?.flat().filter((value)=>Number.isFinite(value)).length ?? 0;
  const orderedHistory = history.slice().sort((a,b)=>Date.parse(a.stored_at||"")-Date.parse(b.stored_at||""));
  const previousOutput = orderedHistory.length>1 ? orderedHistory[orderedHistory.length-2].decision_vector : null;
  const latestOutput = orderedHistory.length ? orderedHistory[orderedHistory.length-1].decision_vector : null;
  const outputSpacing = previousOutput && latestOutput ? Math.hypot(latestOutput[0]-previousOutput[0],latestOutput[1]-previousOutput[1]) : null;
  const pressureBlades = (decision?.feature_trace||[]).filter((feature)=>feature.directional_contribution!=null).slice().sort((a,b)=>Math.abs(b.directional_contribution??0)-Math.abs(a.directional_contribution??0)).slice(0,7);
  return <View style={styles.tracePanel}>
    <View style={styles.marketVectorSummary}>
      <Text style={styles.marketVectorTitle}>Shared market vector · 53 axes</Text>
      <Text style={styles.marketVectorValue}>{marketVector && "coordinates" in marketVector ? `${Object.values(marketVector.coordinates).filter((coordinate) => coordinate.status === "observed").length}/53 observed · ${Object.values(marketVector.coordinates).filter((coordinate) => coordinate.status === "missing").length} missing` : marketVector?.status === "warming_up" ? "Warming up · awaiting source evidence" : "No shared vector available"}</Text>
      <Text style={styles.marketVectorMeta}>{marketVector && "coordinates" in marketVector ? `${marketVector.venue} · ${marketVector.timeframe}` : "Only source-backed dimensions are populated"}</Text>
    </View>
    <Text style={styles.attentionTitle}>Vector space · seven engine dimensions</Text>
    <Text style={styles.attentionCaption}>Fixed 2D projection of the actual R⁷ feature state · decision output is a separate space</Text>
    <Text style={styles.disclaimer}>Pulse describes how actively new market events are arriving. Attend describes how the engine weights the seven inputs before combining them. The connecting lines are recorded attention weights, not proof of cause.</Text>
    <View style={{flexDirection:"row",flexWrap:"wrap",gap:8}}><View style={{flex:1,minWidth:92,padding:10,borderRadius:10,backgroundColor:"#14231B"}}><Text style={styles.engineLabel}>Pulse · event intensity</Text><Text style={styles.engineValue}>{marketState?.event_intensity?.toFixed(5)??"—"}</Text></View><View style={{flex:1,minWidth:92,padding:10,borderRadius:10,backgroundColor:"#14231B"}}><Text style={styles.engineLabel}>Attend · weights</Text><Text style={styles.engineValue}>{attentionCount?`${attentionCount}/49`:"Not reported"}</Text></View><View style={{flex:1,minWidth:92,padding:10,borderRadius:10,backgroundColor:"#14231B"}}><Text style={styles.engineLabel}>Output spacing</Text><Text style={styles.engineValue}>{outputSpacing==null?"Not enough history":outputSpacing.toFixed(6)}</Text></View></View>
    <View style={{padding:11,borderRadius:12,backgroundColor:"#101B14",gap:8}}>
      <Text style={{color:"#7DD6A5",fontSize:9,fontWeight:"800"}}>LIVE PROVIDER INPUT · {lastEvent?.venue || "WAITING"}</Text>
      <Text style={{color:"#EAF1FF",fontSize:11,fontWeight:"700"}}>{lastEvent?.event_type?.replaceAll("_"," ") || "No incoming event"} · {lastEvent?.ts_ms ? new Date(lastEvent.ts_ms).toLocaleTimeString() : "timestamp unavailable"}</Text>
      <View style={{flexDirection:"row",flexWrap:"wrap",gap:12}}>
        {[
          ["Price",marketState?.last_price?.toLocaleString(undefined,{maximumFractionDigits:8})],
          ["Mark price",marketState?.mark_price?.toLocaleString(undefined,{maximumFractionDigits:8})],
          ["Basis bps",marketState?.basis_bps?.toFixed(3)],
          ["Flow imbalance",marketState?.order_flow_imbalance?.toFixed(5)],
          ["Book imbalance",marketState?.liquidity_available ? marketState.liquidity_imbalance?.toFixed(5) : "—"],
          ["OI change",marketState?.open_interest_change?.toFixed(5)],
          ["Liquidation pressure",marketState?.liquidation_pressure?.toFixed(4)],
          ["Event intensity",marketState?.event_intensity?.toFixed(5)],
          ["Spread bps",marketState?.spread_bps?.toFixed(3)],
          ["Quote age ms",marketState?.last_book_ts_ms != null && marketState?.last_event_ts_ms != null ? String(Math.max(0,marketState.last_event_ts_ms-marketState.last_book_ts_ms)) : "—"],
          ["Open interest",marketState?.open_interest?.toLocaleString(undefined,{maximumFractionDigits:4})],
          ["Funding",marketState?.funding_rate?.toFixed(7)],
        ].map(([label,value])=><View key={label} style={{minWidth:"28%"}}>
          <Text style={{color:"#9AADA0",fontSize:8}}>{label}</Text>
          <Text style={{color:"#EDF5EF",fontSize:11,fontWeight:"800"}}>{value ?? "—"}</Text>
        </View>)}
      </View>
    </View>

    <View style={styles.mapWrap}>
      <Svg viewBox="0 0 100 100" width="100%" height={260}>
        <Rect width="100" height="100" fill="#101B14"/>
        {[12,22,32].map((radius)=><Circle key={radius} cx="50" cy="50" r={radius} fill="none" stroke="#315A3D" strokeWidth=".35" strokeDasharray="1.5 2"/>)}
        <Line x1="5" y1="50" x2="95" y2="50" stroke="#7D8BA1" strokeWidth=".5"/>
        <Line x1="50" y1="5" x2="50" y2="95" stroke="#7D8BA1" strokeWidth=".5"/>
        {links.map((link,index)=>{const from=endpoints[link.from],to=endpoints[link.to];return from&&to?<Line key={index} x1={from.x} y1={from.y} x2={to.x} y2={to.y} stroke="#D6A85C" strokeWidth={0.35+link.weight*1.1} opacity={0.18+link.weight*.55}/>:null;})}
        {endpoints.map((point,index)=>point?<React.Fragment key={names[index]}>
          <Line x1="50" y1="50" x2={point.x} y2={point.y} stroke={colors[index]} strokeWidth="1.2"/>
          <Circle cx={point.x} cy={point.y} r="1.8" fill={colors[index]}/>
          <SvgText x={50+Math.cos(directions[index])*43} y={50-Math.sin(directions[index])*43} fill="#52637A" fontSize="3.8" textAnchor="middle">{QOIN_FEATURE_SHORT_NAMES[index]}</SvgText>
        </React.Fragment>:null)}
        <Circle cx="50" cy="50" r="1.8" fill="#FFFFFF"/>
      </Svg>
    </View>
    {names.map((name,index)=><View key={name} style={styles.metric}>
      <Text style={styles.metricLabel}>{explainQoinFeature(name)}</Text>
      <Text style={styles.metricValue}>{raw[index]?.toFixed(4) ?? "—"} → {attended[index]?.toFixed(4) ?? "—"}</Text>
    </View>)}
    <Text style={styles.attentionTitle}>Pressure blades · recorded contributions</Text>
    {pressureBlades.length?pressureBlades.map((feature)=><View key={feature.name} style={styles.metric}><View style={{flex:1,gap:2}}><Text style={styles.metricLabel}>{explainQoinFeature(feature.name)}</Text><Text style={styles.attentionCaption}>{feature.name.replaceAll("_"," ")} · observed {feature.raw_value.toFixed(4)} · normalized {feature.normalized_value.toFixed(4)}</Text></View><Text style={styles.metricValue}>{feature.directional_contribution?.toFixed(4)??"—"}</Text></View>):<Text style={styles.attentionCaption}>Feature-level pressure-blade contributions were not returned for this decision.</Text>}
    <Text style={styles.attentionTitle}>Top directed attention links</Text>
    {links.slice(0,6).map((link,index)=><View key={index} style={styles.metric}>
      <Text style={styles.metricLabel}>{names[link.from]} → {names[link.to]}</Text>
      <Text style={styles.metricValue}>{link.weight.toFixed(4)}</Text>
    </View>)}
    <View style={styles.vectorOutputBridge}>
      <View style={{flex:1}}>
        <Text style={styles.engineLabel}>Resultant decision vector</Text>
        <Text style={styles.engineValue}>{output ? "(" + output[0].toFixed(5) + ", " + output[1].toFixed(5) + ")" : "Not available"}</Text>
      </View>
      <View style={{flex:1}}>
        <Text style={styles.engineLabel}>Engine output</Text>
        <Text style={styles.engineValue}>{decision?.action?.toUpperCase() || "WAIT"}</Text>
      </View>
    </View>
    <Text style={styles.disclaimer}>Attention links are the engine's deterministic weights, not causal proof. The resultant vector and action are read from the backend decision and are not recalculated by this screen.</Text>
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
          <Circle cx="119" cy="72" r="54" fill="#9DE4B0" fillOpacity=".24" stroke="#9DE4B0" strokeWidth="1.5"/>
          <Circle cx="201" cy="72" r="54" fill="#9DE4B0" fillOpacity=".24" stroke="#9DE4B0" strokeWidth="1.5"/>
          <SvgText x="88" y="17" fill="#9DE4B0" fontSize="9" fontWeight="700" textAnchor="middle">{firstSet.label.slice(0,20)}</SvgText>
          <SvgText x="232" y="17" fill="#9DE4B0" fontSize="9" fontWeight="700" textAnchor="middle">{secondSet.label.slice(0,20)}</SvgText>
          <SvgText x="91" y="76" fill="#30445F" fontSize="14" fontWeight="700" textAnchor="middle">{Math.max(0,firstSet.measure.counting_measure-intersectionCount)}</SvgText>
          <SvgText x="160" y="76" fill="#30445F" fontSize="14" fontWeight="700" textAnchor="middle">{intersectionCount}</SvgText>
          <SvgText x="229" y="76" fill="#30445F" fontSize="14" fontWeight="700" textAnchor="middle">{Math.max(0,secondSet.measure.counting_measure-intersectionCount)}</SvgText>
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
        {ledger.durable_history_complete != null ? <Text style={[styles.engineValue,{color:ledger.durable_history_complete ? "#16845B" : "#B7791F"}]}>History {ledger.durable_history_complete ? "complete" : "incomplete"}</Text> : null}
        {ledger.relation_coverage_complete != null ? <Text style={[styles.engineValue,{color:ledger.relation_coverage_complete ? "#16845B" : "#B7791F"}]}>Relation coverage {ledger.relation_coverage_complete ? "complete" : "bounded"}</Text> : null}
        <Text style={styles.engineValue}>Sets {ledger.sets.length}</Text>
        <Text style={styles.engineValue}>Relations {ledger.relations.length}</Text>
        <Text style={styles.engineValue}>Skipped {ledger.skipped_invalid_events}</Text>
        <Text style={styles.engineValue}>Limit {ledger.requested_limit}</Text>
      </View>
      {ledger.universe_truncated ? <Text style={[styles.disclaimer,{color:"#D99528"}]}>Universe capped at {ledger.requested_limit} source documents. Measures below apply only to this returned sample.</Text> : null}
      <Text style={styles.engineLabel}>SET CARDINALITY MAP · COUNTING MEASURE</Text>
      <View style={{gap:8,padding:10,borderRadius:11,backgroundColor:"#101B14"}}>
        {ledger.sets.map((item) => <View key={"measure-"+item.set_id} style={{flexDirection:"row",alignItems:"center",gap:8}}>
          <Text numberOfLines={1} style={{width:112,color:"#B4C5B8",fontSize:9}}>{item.label}</Text>
          <View style={{height:9,flex:1,borderRadius:8,backgroundColor:"#244B33",overflow:"hidden"}}>
            <View style={{height:9,width:percentageWidth(item.measure.counting_measure,ledger.universe_count),borderRadius:8,backgroundColor:"#9DE4B0"}} />
          </View>
          <Text style={{width:24,textAlign:"right",color:"#EDF5EF",fontSize:10,fontWeight:"800"}}>{item.measure.counting_measure}</Text>
        </View>)}
        <Text style={styles.attentionCaption}>Each bar is the exact number of observed event IDs in that set, relative to the returned universe.</Text>
      </View>
      <Text style={styles.engineLabel}>SET INTERSECTION MATRIX · |A ∩ B|</Text>
      <ScrollView horizontal showsHorizontalScrollIndicator={false}>
        <View style={{gap:3,padding:4}}>
          <View style={{flexDirection:"row",alignItems:"center",gap:3}}>
            <View style={{width:106}} />
            {ledger.sets.map((item) => <Text key={"matrix-head-"+item.set_id} style={{width:24,textAlign:"center",color:"#9AADA0",fontSize:7,fontWeight:"800"}}>{item.set_id.split("_").map((part)=>part[0]).join("").toUpperCase()}</Text>)}
          </View>
          {ledger.sets.map((item,rowIndex) => <View key={"matrix-row-"+item.set_id} style={{flexDirection:"row",alignItems:"center",gap:3}}>
            <Text numberOfLines={1} style={{width:106,color:"#B4C5B8",fontSize:8}}>{item.label}</Text>
            {ledger.sets.map((other,columnIndex) => {
              const cell=overlapMatrix[rowIndex][columnIndex];
              return <View key={other.set_id} style={{width:24,height:22,borderRadius:4,alignItems:"center",justifyContent:"center",backgroundColor:"rgba(40,103,220,"+(0.06+cell.intensity*0.42)+")"}}>
                <Text style={{color:"#EDF5EF",fontSize:8,fontWeight:"700"}}>{cell.count}</Text>
              </View>;
            })}
          </View>)}
        </View>
      </ScrollView>
      <Text style={styles.attentionCaption}>Cells show exact shared event-ID counts. Darker cells mean greater overlap relative to the smaller set.</Text>
      <Text style={styles.engineLabel}>SET MEMBERSHIP & MEASURE</Text>
      {ledger.sets.map((item) => <View key={item.set_id} style={{padding:9,borderRadius:9,backgroundColor:"#101B14",gap:4}}>
        <View style={{flexDirection:"row",justifyContent:"space-between",gap:8}}>
          <Text style={styles.traceValue}>{item.label}</Text><Text style={[styles.traceValue,{color:"#9DE4B0"}]}>{item.measure.counting_measure}</Text>
        </View>
        <Text style={styles.attentionCaption}>Counting measure · trade-size {item.measure.trade_size_measure.toFixed(6)} {item.measure.trade_size_unit} · observed {item.measure.trade_size_observed_count} / missing {item.measure.trade_size_missing_count}</Text>
        <Text style={styles.attentionCaption} numberOfLines={2}>Members: {item.member_event_ids.slice(0,5).join(", ") || "∅"}{item.member_event_ids.length>5 ? " … +" + (item.member_event_ids.length-5) : ""}</Text>
      </View>)}
      <Text style={styles.engineLabel}>RELATION FLOW · 60 SECOND WINDOW</Text>
      {ledger.relations.map((item) => <View key={"flow-"+item.relation_id} style={{padding:9,borderRadius:9,backgroundColor:"#101B14",gap:4}}>
        <View style={{flexDirection:"row",alignItems:"center",gap:6}}>
          <Text numberOfLines={2} style={{flex:1,color:"#9DE4B0",fontSize:8,fontWeight:"700"}}>{item.source_set.replaceAll("_"," ")}</Text>
          <Svg viewBox="0 0 100 24" width={92} height={24}>
            <Circle cx="7" cy="12" r="4" fill="#9DE4B0"/>
            <Line x1="12" y1="12" x2="87" y2="12" stroke="#9DE4B0" strokeWidth={item.edge_count ? 1.8 : .7} strokeDasharray={item.edge_count ? undefined : "2 2"}/>
            <SvgText x="85" y="16" fill="#9DE4B0" fontSize="10" fontWeight="700">›</SvgText>
            <Circle cx="93" cy="12" r="4" fill="#9DE4B0"/>
            <SvgText x="50" y="8" fill="#52637A" fontSize="5" textAnchor="middle">{item.edge_count} edges</SvgText>
          </Svg>
          <Text numberOfLines={2} style={{flex:1,textAlign:"right",color:"#9DE4B0",fontSize:8,fontWeight:"700"}}>{item.target_set.replaceAll("_"," ")}</Text>
        </View>
        <View style={{flexDirection:"row",justifyContent:"space-between",gap:8}}>
          <Text style={styles.traceValue}>{item.label}</Text><Text style={[styles.traceValue,{color:"#9DE4B0"}]}>{item.edge_count} edges</Text>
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

function MobileBacktestPanel({ symbol, venue, algorithmId, algorithmVersion, algorithmName }: { symbol: string; venue: string; algorithmId: string; algorithmVersion: string; algorithmName: string }) {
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
  return <View style={{ gap: 10, padding: 13, borderRadius: 16, borderWidth: 1, borderColor: "#E4EAF3", backgroundColor: "#14231B" }}>
    <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
      <View style={{ flex: 1 }}>
        <Text style={{ color: "#EDF5EF", fontSize: 14, fontWeight: "800" }}>Decision &amp; evidence ledger</Text>
        <Text style={{ marginTop: 4, color: "#9AADA0", fontSize: 10 }}>Readable history of engine evaluations and recorded market evidence.</Text>
      </View>
      <Text style={{ color: "#9DE4B0", fontSize: 10, fontWeight: "800" }}>{records.length} RECORDS</Text>
    </View>
    {records.length ? records.map((record) => <View key={record.id} style={{ padding: 11, borderWidth: 1, borderColor: "#244B33", borderRadius: 11, backgroundColor: record.kind === "decision" ? "#1B3827" : "#101B14", gap: 6 }}>
      <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: 6 }}>
        <Text style={{ color: record.kind === "decision" ? "#9DE4B0" : "#8190A4", fontSize: 9, fontWeight: "800", textTransform: "uppercase" }}>{record.kind}</Text>
        <Text style={{ color: "#9AADA0", fontSize: 9 }}>{record.timestamp != null && Number.isFinite(record.timestamp) ? new Date(record.timestamp).toLocaleString() : "Timestamp unavailable"}</Text>
      </View>
      <Text style={{ color: "#34465F", fontSize: 11, fontWeight: "800", textTransform: "capitalize" }}>{record.title}</Text>
      <Text style={{ color: "#B4C5B8", fontSize: 10, lineHeight: 15 }}>{record.summary}</Text>
      <Text selectable style={{ color: "#8996A8", fontSize: 9 }}>Source reference · {record.reference}</Text>
    </View>) : <View style={{ padding: 14, borderRadius: 11, backgroundColor: "#14231B" }}><Text style={{ color: "#9AADA0", fontSize: 11 }}>No persisted evidence or decision records are available for this instrument yet.</Text></View>}
    <Text style={{ color: "#9AADA0", fontSize: 9, lineHeight: 14 }}>Read-only research history. This view reflects records returned by the API; it does not claim immutable audit storage or persisted set relationships.</Text>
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
] as const;

function MobileBrokerCollectionPanel() {
  const [directory,setDirectory]=useState<Array<{id:string;name:string;kind:string;status:string;selectable:boolean}>>([...MOBILE_BROKER_DIRECTORY]);
  const [selected,setSelected]=useState<string[]>([]);
  const [capital,setCapital]=useState("100");
  const [currency,setCurrency]=useState("USD");
  const [preferencesReady,setPreferencesReady]=useState(false);
  const [readiness,setReadiness]=useState<{selected_count:number;execution_ready_count:number;connected_account_count:number;can_submit:boolean;dispatch_enabled:boolean;message:string;blockers:string[]}|null>(null);
  useEffect(()=>{
    let active=true;
    void getQoinBrokerCatalogue().then((catalogue)=>{if(active)setDirectory(catalogue.items.map((broker)=>({id:broker.id,name:broker.name,kind:broker.provider_kind==="exchange"?"Crypto exchange":"Forex broker",status:"Qoin "+broker.execution_status.replaceAll("_"," "),selectable:broker.selectable})));}).catch(()=>undefined);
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
  return <View style={{gap:11,padding:14,borderWidth:1,borderColor:"#E4EAF3",borderRadius:15,backgroundColor:"#14231B"}}>
    <View style={{flexDirection:"row",justifyContent:"space-between",gap:8,alignItems:"center"}}><View style={{flex:1,gap:4}}><Text style={styles.kicker}>EXECUTION VENUES</Text><Text style={styles.newsTitle}>Broker collection</Text><Text style={styles.noteCopy}>Choose providers for Qoin’s execution-readiness check. Account authorization is separate; trades remain blocked until every selected account is verified.</Text></View><Text style={styles.coverageStatus}>{selected.length}/20</Text></View>
    {directory.map((broker)=><View key={broker.id} style={{gap:6,paddingVertical:10,borderTopWidth:1,borderTopColor:"#244B33"}}>
      <View style={{flexDirection:"row",alignItems:"center",justifyContent:"space-between",gap:8}}><View style={{flex:1,gap:3}}><Text style={{color:"#EDF5EF",fontSize:12,fontWeight:"800"}}>{broker.name}</Text><Text style={{color:"#9AADA0",fontSize:8}}>{broker.kind}</Text></View>
        {broker.selectable?<Pressable accessibilityRole="button" accessibilityState={{selected:selected.includes(broker.id)}} onPress={()=>setSelected((current)=>current.includes(broker.id)?current.filter((id)=>id!==broker.id):current.length<20?[...current,broker.id]:current)} style={{paddingVertical:7,paddingHorizontal:12,borderRadius:20,backgroundColor:selected.includes(broker.id)?"#EAF6EF":"#EDF3FF"}}><Text style={{color:selected.includes(broker.id)?"#16845B":"#9DE4B0",fontSize:9,fontWeight:"800"}}>{selected.includes(broker.id)?"Selected":"Select"}</Text></Pressable>:<Text style={{color:"#A36B12",fontSize:8,fontWeight:"800"}}>DATA ONLY</Text>}
      </View>
      <Text style={{color:"#9AADA0",fontSize:9,lineHeight:14}}>{broker.status}</Text>
    </View>)}
    <View accessibilityLiveRegion="polite" style={{gap:5,padding:11,borderRadius:11,backgroundColor:"#101B14"}}><Text style={styles.engineLabel}>TRADE CONNECTION STATUS</Text><Text style={styles.engineValue}>{readiness?`${readiness.connected_account_count} connected · ${readiness.execution_ready_count}/${readiness.selected_count} ready · ${readiness.dispatch_enabled?"Dispatch enabled":"Dispatch blocked"}`:"Checking selected providers…"}</Text><Text style={styles.coverageDisclaimer}>{readiness?.message||"Waiting for broker readiness API."}</Text>{readiness?.blockers?.map((item)=><Text key={item} style={styles.coverageDisclaimer}>{item}</Text>)}</View>
    <View style={{gap:7,padding:11,borderRadius:11,backgroundColor:"#14231B"}}>
      <Text style={styles.engineLabel}>PORTFOLIO BASE CURRENCY</Text>
      <View style={{flexDirection:"row",flexWrap:"wrap",gap:6}}>{["USD","EUR","GBP","KES","USDT"].map((value)=><Pressable key={value} onPress={()=>setCurrency(value)} style={{paddingVertical:6,paddingHorizontal:10,borderRadius:18,backgroundColor:currency===value?"#1B3827":"#14231B",borderWidth:1,borderColor:currency===value?"#9AB8F1":"#E1E8F1"}}><Text style={{color:currency===value?"#9DE4B0":"#8794A7",fontSize:8,fontWeight:"800"}}>{value}</Text></Pressable>)}</View>
      <Text style={styles.engineLabel}>EQUAL TARGET NOTIONAL · {currency} · PREVIEW</Text>
      <TextInput value={capital} onChangeText={setCapital} keyboardType="decimal-pad" accessibilityLabel={"Portfolio notional in "+currency+" for allocation preview"} style={[styles.backtestInput,{backgroundColor:"#14231B"}]} placeholder="Portfolio notional"/>
      <View style={{flexDirection:"row",justifyContent:"space-between"}}><Text style={styles.attentionCaption}>Selected venue preferences</Text><Text style={styles.engineValue}>{selected.length}</Text></View>
      <View style={{flexDirection:"row",justifyContent:"space-between"}}><Text style={styles.attentionCaption}>Illustrative target per selected venue · {currency}</Text><Text style={styles.engineValue}>{perAccount==null?"—":perAccount.toLocaleString(undefined,{maximumFractionDigits:2})}</Text></View>
    </View>
    <Text style={styles.coverageDisclaimer}>{selected.length?"Signed-in preferences are saved to the user profile and checked by the backend readiness API. Account linking and server-side eligibility checks remain required.":"No execution account is connected. Select a listed adapter to save a local preference."} Equal split is a target notional, not a guaranteed fill. Every selected account must pass minimum, margin, risk and readiness checks or the complete plan is blocked; no account is skipped, consolidated or given another account’s share.</Text>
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



function DemoInstrumentCollection({ title, items }: { title: string; items: typeof DEMO_ARCHIVE }) {
  return <View style={{marginTop:18,padding:12,borderRadius:14,backgroundColor:"#101B14",borderWidth:1,borderColor:"#244B33",gap:9}}>
    <View style={{flexDirection:"row",justifyContent:"space-between",alignItems:"center"}}><View style={{flex:1,gap:3}}><Text style={{color:"#9DE4B0",fontSize:8,fontWeight:"800",letterSpacing:1}}>SAMPLE DATASET</Text><Text style={{color:"#EDF5EF",fontSize:16,fontWeight:"800"}}>{title}</Text><Text style={{color:"#9AADA0",fontSize:9}}>Structured instrument examples · no live prices</Text></View><Text style={{color:"#9DE4B0",fontSize:8,fontWeight:"800"}}>{items.length} ITEMS</Text></View>
    {items.map((item,index)=><View key={item.id} style={{padding:10,borderRadius:10,backgroundColor:"#14231B",gap:5}}>
      <View style={{flexDirection:"row",alignItems:"center",justifyContent:"space-between"}}><Text style={{color:"#EDF5EF",fontSize:12,fontWeight:"800"}}>{item.symbol} · {item.name}</Text><Text style={{color:"#9DE4B0",fontSize:8,fontWeight:"800"}}>{String(index+1).padStart(2,"0")}</Text></View>
      <Text style={{color:"#9AADA0",fontSize:9}}>{item.assetClass.toUpperCase()} · {item.category} · {item.venue}</Text>
      <Text style={{color:"#B4C5B8",fontSize:9,lineHeight:14}}>{item.thesis}</Text>
      <View style={{flexDirection:"row",justifyContent:"space-between"}}><Text style={{color:"#9AADA0",fontSize:8}}>{item.horizon} horizon</Text><Text style={{color:item.risk==="Elevated"?"#D9BD84":item.risk==="Moderate"?"#B4C5B8":"#9DE4B0",fontSize:8,fontWeight:"800"}}>{item.risk} risk</Text></View>
    </View>)}
    <Text style={{color:"#819789",fontSize:8,lineHeight:13}}>{DEMO_CONTENT_NOTICE}</Text>
  </View>;
}

function DemoMechanicsChatLibrary() {
  const [expanded,setExpanded]=useState<string|null>(null);
  return <View style={{marginTop:18,padding:12,borderRadius:14,backgroundColor:"#101B14",borderWidth:1,borderColor:"#244B33",gap:8}}>
    <Text style={{color:"#9DE4B0",fontSize:8,fontWeight:"800",letterSpacing:1}}>MECHANICS LIBRARY · SAMPLE</Text>
    <Text style={{color:"#EDF5EF",fontSize:16,fontWeight:"800"}}>Research conversations</Text>
    <Text style={{color:"#9AADA0",fontSize:9,lineHeight:14}}>Twenty structured examples covering model mechanics, market data, risk and research validation.</Text>
    {DEMO_MECHANICS_CHATS.map((chat,index)=><View key={chat.id} style={{borderRadius:10,backgroundColor:"#14231B",overflow:"hidden"}}>
      <Pressable onPress={()=>setExpanded((current)=>current===chat.id?null:chat.id)} style={{padding:11,flexDirection:"row",alignItems:"center",gap:9}}><Text style={{color:"#9DE4B0",fontSize:8,fontWeight:"800"}}>{String(index+1).padStart(2,"0")}</Text><View style={{flex:1,gap:3}}><Text style={{color:"#EDF5EF",fontSize:10,fontWeight:"800"}}>{chat.title}</Text><Text style={{color:"#9AADA0",fontSize:8}}>{chat.topic} · {chat.updated}</Text></View><Text style={{color:"#9DE4B0",fontSize:16}}>{expanded===chat.id?"−":"+"}</Text></Pressable>
      {expanded===chat.id?<View style={{padding:10,paddingTop:0,gap:8}}><View style={{padding:9,borderRadius:8,backgroundColor:"#101B14"}}><Text style={{color:"#9DE4B0",fontSize:7,fontWeight:"800"}}>QUESTION</Text><Text style={{color:"#B4C5B8",fontSize:9,lineHeight:14,marginTop:4}}>{chat.prompt}</Text></View><View style={{padding:9,borderRadius:8,backgroundColor:"#1B3827"}}><Text style={{color:"#9DE4B0",fontSize:7,fontWeight:"800"}}>QOIN EXPLANATION · SAMPLE</Text><Text style={{color:"#EDF5EF",fontSize:9,lineHeight:14,marginTop:4}}>{chat.response}</Text></View><Text style={{color:"#9DE4B0",fontSize:8,fontWeight:"800"}}>NEXT CHECK</Text><Text style={{color:"#B4C5B8",fontSize:9,lineHeight:14}}>{chat.followUp}</Text><Text style={{color:"#819789",fontSize:8}}>{chat.method}</Text></View>:null}
    </View>)}
    <Text style={{color:"#819789",fontSize:8,lineHeight:13}}>{DEMO_CONTENT_NOTICE}</Text>
  </View>;
}

export function ArchiveExploreScreen({ mode, onAuthRequested, onHeaderVisibilityChange }: Props) {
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
  const [query, setQuery] = useState("");
  const [market, setMarket] = useState("All");
  const [venueFilter, setVenueFilter] = useState("All exchanges");
  const [quoteCurrencyFilter, setQuoteCurrencyFilter] = useState("All quotes");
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
  const [marketVector, setMarketVector] = useState<QoinMarketVectorResponse | null>(null);
  const [streamStatus, setStreamStatus] = useState("disconnected");
  const [lastEvent, setLastEvent] = useState<QoinStreamUpdate["event"] | null>(null);
  const [news, setNews] = useState<QoinNewsItem[]>([]);
  const [newsStatus, setNewsStatus] = useState("loading");
  const [newsCategory, setNewsCategory] = useState("general");
  const [macroEvents, setMacroEvents] = useState<QoinMacroEvent[]>([]);
  const [calendarStatus, setCalendarStatus] = useState("loading");
  const [notifications, setNotifications] = useState<QoinNotification[]>([]);
  const [notificationPreferences, setNotificationPreferences] = useState<QoinNotificationPreferences | null>(null);
  const [notificationPreferencesStatus, setNotificationPreferencesStatus] = useState("loading");
  const [notificationsOpen, setNotificationsOpen] = useState(false);
  const [advancedResearchOpen, setAdvancedResearchOpen] = useState(false);
  const [accountOpen, setAccountOpen] = useState(false);
  const [profileOpen, setProfileOpen] = useState(false);
  const [firebaseUser, setFirebaseUser] = useState<User | null>(null);
  const [avatarUrl, setAvatarUrl] = useState<string | null>(null);
  const [avatarBusy, setAvatarBusy] = useState(false);
  const [algorithmBySymbol, setAlgorithmBySymbol] = useState<Record<string, 0 | 1>>({});
  const [expandedFeatureCardBySymbol, setExpandedFeatureCardBySymbol] = useState<Record<string, boolean>>({});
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
        setFirebaseUser(user);
        setAvatarUrl(null);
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
          if (active && requestGeneration === generation) Alert.alert("Archive unavailable", error instanceof Error ? error.message : "Could not load your archive.");
        });
      });
      return () => { active = false; unsubscribe(); };
    } catch {
      return () => { active = false; };
    }
  }, []);
  useEffect(()=>{
    let active=true;
    if(!firebaseUser){setSelectedAlgorithmBySymbol({});setAlgorithmDecisions({});return;}
    setSelectedAlgorithmBySymbol({});setAlgorithmDecisions({});
    getQoinAlgorithmSelections().then(({items})=>{
      if(active)setSelectedAlgorithmBySymbol(Object.fromEntries(items.map((item)=>[item.symbol,item.algorithm_id==="qoin-flow-momentum"?"qoin-vector-baseline":item.algorithm_id])));
    }).catch((error:unknown)=>{if(active)Alert.alert("Algorithm selections unavailable",error instanceof Error?error.message:"Could not load saved algorithms.");});
    return()=>{active=false;};
  },[firebaseUser?.uid]);
  useEffect(()=>{
    if(!firebaseUser||!items.length){setAlgorithmDecisions({});return;}
    let active=true;
    const load=()=>{void Promise.all(items.map(async(item)=>{
      try{return [item.symbol,await getQoinAlgorithmDecision(item.engineSymbol)] as const;}catch{return null;}
    })).then((results)=>{if(active)setAlgorithmDecisions((current)=>({...current,...Object.fromEntries(results.filter((entry):entry is NonNullable<typeof entry>=>entry!==null))}));});};
    load();const timer=setInterval(load,10000);
    return()=>{active=false;clearInterval(timer);};
  },[firebaseUser?.uid,items,selectedAlgorithmBySymbol]);
  const selectCardAlgorithm=async(item:Instrument,algorithmId:string)=>{
    if(!firebaseUser){pendingAlgorithmActionRef.current={symbol:item.symbol,algorithmId};requireAuthentication("Sign in to save this research approach as your personal default.");return;}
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
    if(!firebaseUser||!pendingAlgorithmActionRef.current||!catalogue?.algorithms.length)return;
    const pending=pendingAlgorithmActionRef.current;
    const item=items.find((candidate)=>candidate.symbol===pending.symbol);
    const ready=catalogue.algorithms.some((candidate)=>candidate.algorithm_id===pending.algorithmId&&candidate.status==="active");
    if(!item||!ready)return;
    pendingAlgorithmActionRef.current=null;
    void selectCardAlgorithm(item,pending.algorithmId);
  },[firebaseUser?.uid,items,catalogue?.algorithms]);
  const chooseAvatar = async () => {
    const permission = await ImagePicker.requestMediaLibraryPermissionsAsync();
    if (!permission.granted) { Alert.alert("Photo access needed", "Allow Qoin to access your photo library to change your profile picture."); return; }
    const selection = await ImagePicker.launchImageLibraryAsync({ mediaTypes: ImagePicker.MediaTypeOptions.Images, allowsEditing: true, aspect: [1, 1], quality: 0.85 });
    if (selection.canceled || !selection.assets[0]) return;
    setAvatarBusy(true);
    try { const response = await fetch(selection.assets[0].uri); const rawBlob = await response.blob(); const blob = new Blob([rawBlob], { type: selection.assets[0].mimeType || rawBlob.type || "image/jpeg" }); const url = await uploadQoinAvatar(blob); setAvatarUrl(url); setAccountOpen(false); }
    catch (error) { Alert.alert("Avatar upload failed", error instanceof Error ? error.message : "Try another image."); }
    finally { setAvatarBusy(false); }
  };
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
    if (!firebaseUser) { setNotifications([]); return; }
    let active = true;
    void getQoinNotifications().then((result) => { if (active) setNotifications(result.notifications); })
      .catch(() => { /* Keep local stream notifications available if history is offline. */ });
    return () => { active = false; };
  }, [firebaseUser?.uid]);
  useEffect(() => {
    if (!firebaseUser) { setNotificationPreferences(null); setNotificationPreferencesStatus("Sign in to manage alert preferences."); return; }
    let active = true;
    setNotificationPreferencesStatus("Loading preferences…");
    void getQoinNotificationPreferences().then((preferences) => {
      if (!active) return;
      setNotificationPreferences(preferences);
      setNotificationPreferencesStatus("Preferences synced to your Qoin account.");
    }).catch(() => { if (active) setNotificationPreferencesStatus("Notification preferences are unavailable right now."); });
    return () => { active = false; };
  }, [firebaseUser?.uid]);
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
  const availableVenues = useMemo(() => [...new Set(items.map((item) => item.venue).filter(Boolean))].sort((a, b) => a.localeCompare(b)), [items]);
  const availableQuotes = useMemo(() => [...new Set(items.map((item) => item.quoteCurrency).filter((value): value is string => Boolean(value)))].sort((a, b) => a.localeCompare(b)), [items]);
  const discovered = useMemo(() => items.filter((item) => !item.archived && (market === "All" || item.market === market) && (venueFilter === "All exchanges" || item.venue === venueFilter) && (quoteCurrencyFilter === "All quotes" || item.quoteCurrency === quoteCurrencyFilter) && `${item.name} ${item.symbol} ${item.venue} ${item.quoteCurrency || ""}`.toLowerCase().includes(query.toLowerCase())), [items, market, venueFilter, quoteCurrencyFilter, query]);
  const requireAuthentication = (_reason = "Sign in to access this private Qoin feature.") => {
    setAccountOpen(false);
    onAuthRequested();
  };
  const openInstrument = (item: Instrument) => {
    setMechanicsTab((selectedAlgorithmBySymbol[item.engineSymbol]||"qoin-vector-baseline")==="qoin-measure-ledger-v2"?"sets":"vector");
    setSelected(item);
  };
  const toggle = (symbol: string) => {
    const target = items.find((item) => item.symbol === symbol);
    if (!target) return;
    if (!firebaseUser) {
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
      Alert.alert("Archive could not be saved", error instanceof Error ? error.message : "Try again.");
    });
  };
  useEffect(() => { let active = true; getQoinAlgorithmCatalogue().then((data) => { if (active) { setCatalogue(data); setCatalogueStatus("loaded"); } }).catch(() => { if (active) setCatalogueStatus("unavailable"); }); return () => { active = false; }; }, []);
  useEffect(() => {
    let active = true;
    getQoinInstruments().then(({ items }) => {
      if (!active) return;
      const colors = ["#E6A23C", "#6477DF", "#8B72E8", "#4D91D8", "#76A85A", "#8895A7"];
      const canonicalItems = items.filter((item): item is typeof item & { venue_id: string } =>
        typeof item.venue_id === "string" && item.venue_id.trim().length > 0);
      const missingVenueCount = items.length - canonicalItems.length;
      setRegistryError(missingVenueCount ? `${missingVenueCount} registry entries were excluded because they lack a canonical venue ID.` : "");
      setItems(canonicalItems.map((item, index) => ({
        symbol: item.symbol, engineSymbol: item.engine_symbol, name: item.name,
        market: item.asset_class, detail: item.description, venue: item.venue, engineVenue: item.venue_id, provider: item.provider, providerStatus: item.provider_status, quoteCurrency: item.quote_currency || undefined,
        archived: archivedSymbolsRef.current?.includes(item.symbol) ?? false, tint: colors[index % colors.length],
      })));
    }).catch((error: unknown) => { if (active) setRegistryError(error instanceof Error ? error.message : "Instrument registry unavailable. No local instruments are substituted."); });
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
  const data = mode === "Archive" ? archived : discovered;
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
    (firebaseUser ? getQoinAlgorithmDecision(selected.engineSymbol, selected.engineVenue) : getInstrumentVector(selected.engineSymbol, selected.engineVenue)).then((result) => {
      if (!current) return;
      if (result.action || result.decision_vector) {
        setVector(result);
        setLiveBySymbol((current) => ({ ...current, [selected.engineSymbol.toUpperCase()]: { ...current[selected.engineSymbol.toUpperCase()], decision: result } }));
      } else {
        setVectorError(result.reason || "No persisted engine vector exists for this instrument yet.");
      }
    }).catch((error: unknown) => {
      if (current) setVectorError(error instanceof Error ? error.message : "Engine vector is unavailable.");
    }).finally(() => {
      if (current) setVectorLoading(false);
    });
    return () => { current = false; };
  }, [selected?.engineSymbol, selectedAlgorithmId, firebaseUser?.uid]);
  useEffect(() => {
    if (!selected) { setVectorHistory([]); setRawEvents([]); setSetLedger(null); setSetLedgerStatus("Select an instrument to inspect V2 sets."); setMarketState(null); setLastEvent(null); return; }
    let active = true;
    setVectorHistory([]);
    setRawEvents([]);
    setSetLedger(null);
    setSetLedgerStatus("Loading set memberships and temporal relations…");
    getQoinMarketState(selected.engineSymbol, selected.engineVenue).then((state) => { if (active) setMarketState(state); }).catch(() => undefined);
    setMarketVector(null);
    getQoinMarketVector(selected.engineSymbol, selected.engineVenue).then((value) => { if (active) setMarketVector(value); }).catch(() => undefined);
    getQoinSetLedger(selected.engineSymbol, 1000, selected.engineVenue).then((result) => { if (active) { setSetLedger(result); setSetLedgerStatus("Loaded"); } }).catch((error: unknown) => { if (active) setSetLedgerStatus(error instanceof Error ? error.message : "Set ledger unavailable."); });
    if (selectedAlgorithmId==="qoin-vector-baseline") getInstrumentVectorHistory(selected.engineSymbol, 500, selected.engineVenue).then((result) => { if (active) setVectorHistory(result.items); }).catch(() => undefined); else setVectorHistory([]);
    getQoinEvents(selected.engineSymbol, 1000, selected.engineVenue).then((result) => { if (active) { setRawEvents(result.items.slice().reverse()); const latest = result.items[result.items.length - 1]; setLastEvent(latest ? { event_id: latest.event_id, venue: latest.venue, symbol: latest.symbol, event_type: latest.event_type, ts_ms: latest.ts_ms, price: latest.price, size: latest.size, side: latest.side, bid: latest.bid, ask: latest.ask, bid_size: latest.bid_size, ask_size: latest.ask_size, funding_rate: latest.funding_rate, open_interest: latest.open_interest, liquidation_side: latest.liquidation_side } : null); } }).catch(() => undefined);
    return () => { active = false; };
  }, [selected?.engineSymbol, selectedAlgorithmId, firebaseUser?.uid]);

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
          if (update.market_vector) setMarketVector(update.market_vector);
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
            (firebaseUser ? getQoinAlgorithmDecision(selected.engineSymbol, selected.engineVenue) : getInstrumentVector(selected.engineSymbol, selected.engineVenue)),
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
        <View style={styles.topline}><Text style={styles.brand}>qoin</Text><View style={styles.topActions}><Pressable accessibilityRole="button" accessibilityLabel="Open account menu" onPress={() => setAccountOpen(true)} style={styles.avatar}>{(avatarUrl || firebaseUser?.photoURL) ? <Image source={{ uri: avatarUrl || firebaseUser?.photoURL || "" }} style={styles.avatarImage} /> : <Text style={styles.avatarText}>{(firebaseUser?.displayName || firebaseUser?.email || "Q").slice(0,1).toUpperCase()}</Text>}</Pressable></View></View>
                
        {mode === "Explore" && registryError ? <Text accessibilityRole="alert" style={styles.disclaimer}>Instrument registry unavailable: {registryError}. No sample instruments are being substituted.</Text> : null}
         {mode === "Explore" ? (
          <>
            <View style={styles.exchangePicker}>
              <Text style={styles.kicker}>EXCHANGE / VENUE</Text>
              <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.exchangeChips}>
                {["All exchanges", ...availableVenues].map((venue) => <Pressable key={venue} onPress={() => setVenueFilter(venue)} style={[styles.exchangeChip, venueFilter === venue && styles.exchangeChipActive]}><Text style={[styles.exchangeChipText, venueFilter === venue && styles.exchangeChipTextActive]}>{venue}</Text></Pressable>)}
              </ScrollView>
              <Text style={styles.kicker}>QUOTE CURRENCY</Text>
              <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.exchangeChips}>
                {["All quotes", ...availableQuotes].map((currency) => <Pressable key={currency} onPress={() => setQuoteCurrencyFilter(currency)} style={[styles.exchangeChip, quoteCurrencyFilter === currency && styles.exchangeChipActive]}><Text style={[styles.exchangeChipText, quoteCurrencyFilter === currency && styles.exchangeChipTextActive]}>{currency}</Text></Pressable>)}
              </ScrollView>
              <Pressable onPress={() => { setVenueFilter("All exchanges"); setQuoteCurrencyFilter("All quotes"); }}><Text style={styles.exchangeReset}>Reset market filters</Text></Pressable>
            </View>
            <View style={styles.search}><Text style={styles.searchIcon}>⌕</Text><TextInput value={query} onChangeText={setQuery} placeholder="Search instruments, symbols or venues" placeholderTextColor="#A4AFBD" style={styles.searchInput} /></View>
            <View style={styles.filters}>{["All", "Crypto", "Equities", "FX", "Indices", "Commodities"].map((name) => <Pressable key={name} onPress={() => setMarket(name)} style={[styles.filter, market === name && styles.filterActive]}><Text style={[styles.filterText, market === name && styles.filterTextActive]}>{name}</Text></Pressable>)}</View>
            <Pressable onPress={() => setAdvancedResearchOpen((value) => !value)} style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 12, padding: 15, borderRadius: 14, borderWidth: 1, borderColor: "#244B33", backgroundColor: "#14231B" }}>
              <View style={{ flex: 1, gap: 4 }}><Text style={{ color: "#EDF5EF", fontSize: 13, fontWeight: "800" }}>Advanced research and operations</Text><Text style={{ color: "#9AADA0", fontSize: 10 }}>Coverage, broker readiness, multi-horizon analysis and paper operations</Text></View>
              <Text style={{ color: "#9DE4B0", fontSize: 20 }}>{advancedResearchOpen ? "−" : "+"}</Text>
            </Pressable>
            {advancedResearchOpen ? <View style={{ gap: 12, marginTop: 12 }}><MobileBrokerCollectionPanel /><MultiHorizonPanel instruments={instruments} /><InvestmentPlanPanel user={firebaseUser} /><MobileOperatingCyclePanel authenticated={Boolean(firebaseUser)} accountKey={firebaseUser?.uid || ""} onRequireAuth={requireAuthentication} /></View> : null}
          </>
        ) : null}

        {data.length ? data.map((item) => {
          const live=liveBySymbol[item.engineSymbol.toUpperCase()];
          const decision=algorithmDecisions[item.symbol] || live?.decision;
          const spreadGate=decision?.diagnostics?.spread_within_limit;
          const quoteFresh=decision?.diagnostics?.spread_fresh;
          const page=algorithmBySymbol[item.symbol]??0;
          const cardLedger=cardLedgers[item.symbol];
          const ledgerStatus=cardLedgerStatus[item.symbol]||"idle";
          const setPage=(next:0|1)=>{setAlgorithmBySymbol((current)=>({...current,[item.symbol]:next}));if(next===1)loadCardLedger(item);};
          const sourceTime=decision?.input_event?.event_ts_ms;
          const activeAlgorithmId=selectedAlgorithmBySymbol[item.engineSymbol]||"qoin-vector-baseline";
          const activeAlgorithm=catalogue?.algorithms.find((entry)=>entry.algorithm_id===activeAlgorithmId&&entry.status==="active");
          const contributors=(decision?.feature_trace||[]).filter((feature)=>feature.directional_contribution!=null).slice().sort((a,b)=>Math.abs(b.directional_contribution??0)-Math.abs(a.directional_contribution??0)).slice(0,3);
          return <View key={item.symbol} style={styles.card}>
            <View onTouchStart={(event)=>{cardTouchStart.current[item.symbol]=event.nativeEvent.pageX;}} onTouchEnd={(event)=>{const start=cardTouchStart.current[item.symbol],end=event.nativeEvent.pageX;if(start!=null&&Math.abs(end-start)>38)setPage(end<start?1:0);delete cardTouchStart.current[item.symbol];}}>
              <Pressable onPress={()=>openInstrument(item)} style={styles.cardMain}>
                <View style={[styles.assetMark,{backgroundColor:item.tint}]}><Text style={styles.assetMarkText}>{item.symbol.slice(0,1)}</Text></View>
                <View style={styles.assetCopy}><Text style={styles.assetName}>{item.name}</Text><Text style={styles.assetMeta}>{item.symbol} · {item.market}</Text></View>
                <Text style={styles.arrow}>↗</Text>
              </Pressable>
              <View style={styles.cardMetaRow}>
                <Text style={styles.cardMetaChip}>{item.market}</Text><Text style={styles.cardMetaChip}>{item.venue}</Text>
                <Text style={[styles.cardMetaChip,item.providerStatus?.toLowerCase().includes("connected")&&styles.cardMetaLive]}>{item.providerStatus||"Provider unknown"}</Text>
                <Text style={styles.cardMetaChip}>PRICE · {live?.state?.last_price?.toLocaleString(undefined,{maximumFractionDigits:8})??"—"}</Text>
              </View>
              {page===0?<View style={[styles.cardPager,{flexDirection:"column",alignItems:"stretch",gap:8}]}>
                <View style={{flexDirection:"row",alignItems:"center",justifyContent:"space-between",flexWrap:"wrap"}}><Text style={styles.cardKicker}>RESEARCH APPROACH</Text><Text style={styles.cardPagerStatus}>{decision?.action?.toUpperCase()||"WAITING FOR DATA"}</Text></View>
                <Text style={{color:"#EDF5EF",fontSize:15,fontWeight:"800"}}>{activeAlgorithm?.display_name||"Vector research"}</Text>
                <Text style={styles.cardReasonText}>{activeAlgorithm?.description||"A plain-language description of this research approach is not currently available."}</Text>
                <View style={{flexDirection:"row",alignItems:"baseline",gap:8}}><Text style={styles.cardPagerValue}>{decision?.action?.toUpperCase()||"NOT YET ASSESSED"}</Text><Text style={styles.cardMetaLabel}>{decision?"STORED RESEARCH ASSESSMENT · NOT AN ORDER":"NO STORED ASSESSMENT"}</Text></View>
                <Text style={styles.cardReasonText}>{decision?.reason||"The engine has not returned an explanation for this state. Missing data is not a trading direction."}</Text>
                <Text style={styles.cardMetaLabel}>WHAT IS INFLUENCING THIS?</Text>
                {contributors.length?contributors.map((feature)=><View key={feature.name} style={{flexDirection:"row",justifyContent:"space-between",gap:8,paddingVertical:4,borderTopWidth:1,borderTopColor:"#244B33"}}><Text style={{flex:1,color:"#B4C5B8",fontSize:9}}>{explainQoinFeature(feature.name)}</Text><Text style={styles.cardMetaValue}>{feature.directional_contribution?.toFixed(4)??"—"}</Text></View>):<Text style={styles.cardMetaLabel}>Feature-level contributions are not available in this decision.</Text>}
                <Text style={styles.cardMetaLabel}>RISK CHECKS · SPREAD {spreadGate==null?"NOT REPORTED":spreadGate?"WITHIN LIMIT":"OUTSIDE LIMIT"} · QUOTE {quoteFresh==null?"NOT REPORTED":quoteFresh?"FRESH":"STALE"}</Text>
                <Pressable onPress={()=>setExpandedFeatureCardBySymbol((current)=>({...current,[item.symbol]:!current[item.symbol]}))} style={{paddingVertical:8,borderTopWidth:1,borderTopColor:"#244B33"}}><Text style={{color:"#9DE4B0",fontSize:9,fontWeight:"800"}}>{expandedFeatureCardBySymbol[item.symbol]?"Hide":"Inspect"} seven technical inputs</Text></Pressable>
                {expandedFeatureCardBySymbol[item.symbol]?<View style={{flexDirection:"row",flexWrap:"wrap",gap:6}}>{QOIN_FEATURE_NAMES.map((name)=><View key={name} style={{width:"31%",minWidth:78,padding:7,borderRadius:8,backgroundColor:"#182A20"}}><Text style={[styles.cardMetaLabel,{fontSize:8}]}>{explainQoinFeature(name)}</Text><Text style={styles.cardMetaValue}>{decision?.features?.[name]?.toFixed(3)??"—"}</Text></View>)}</View>:null}
                <Text style={styles.cardMetaLabel}>{decision?.strategy_version||"Strategy version unavailable"} · {sourceTime?new Date(sourceTime).toLocaleString():"No source event timestamp"}</Text>
              </View>:<View style={[styles.cardPager,{flexDirection:"column",alignItems:"stretch",gap:9}]}>
                <View style={{flexDirection:"row",alignItems:"center",justifyContent:"space-between"}}><Text style={styles.cardKicker}>EVIDENCE & RELATIONS</Text><Text style={styles.cardPagerStatus}>{cardLedger?"EVIDENCE LOADED":ledgerStatus==="loading"?"LOADING":ledgerStatus==="unavailable"?"UNAVAILABLE":"ON DEMAND"}</Text></View>
                {cardLedger?<><View style={{flexDirection:"row",flexWrap:"wrap",gap:8}}>{[["UNIVERSE",cardLedger.universe_count],["SETS",cardLedger.sets.length],["RELATIONS",cardLedger.relations.length]].map(([label,value])=><View key={String(label)} style={{flex:1,minWidth:72,padding:9,borderRadius:9,backgroundColor:"#182A20"}}><Text style={styles.cardMetaLabel}>{label}</Text><Text style={styles.cardPagerValue}>{value}</Text></View>)}</View>
                  {cardLedger.sets.slice(0,5).map((set)=><View key={set.set_id} style={{flexDirection:"row",alignItems:"center",gap:7}}><Text numberOfLines={1} style={{width:105,color:"#B4C5B8",fontSize:8}}>{set.label}</Text><View style={{flex:1,height:7,borderRadius:6,backgroundColor:"#244B33",overflow:"hidden"}}><View style={{height:7,width:percentageWidth(set.measure.counting_measure,cardLedger.universe_count),backgroundColor:"#9DE4B0"}}/></View><Text style={{width:22,textAlign:"right",fontSize:9,color:"#EDF5EF"}}>{set.measure.counting_measure}</Text></View>)}
                  <Text style={styles.cardMetaLabel}>{cardLedger.universe_truncated?"Evidence sample is capped.":"Membership is derived from persisted event IDs."}</Text></>:<View style={{gap:7}}><Text style={styles.cardReasonText}>{ledgerStatus==="loading"?"Loading persisted event memberships and measures…":ledgerStatus==="unavailable"?"V2 ledger evidence is unavailable for this instrument.":"Swipe to load the set and ledger model."}</Text>{ledgerStatus==="unavailable"?<Pressable onPress={()=>{setCardLedgerStatus((current)=>{const next={...current};delete next[item.symbol];return next;});loadCardLedger(item);}} style={styles.addButton}><Text style={styles.addText}>Retry evidence load</Text></Pressable>:null}</View>}
              </View>}
              <View style={styles.cardPagerFooter}><View style={styles.cardPagerDots}>
                <Pressable accessibilityLabel="Show vector research details" accessibilityState={{selected:page===0}} onPress={()=>setPage(0)} style={[styles.cardPagerDot,page===0&&styles.cardPagerDotActive]}/>
                <Pressable accessibilityLabel="Show evidence and relations details" accessibilityState={{selected:page===1}} onPress={()=>setPage(1)} style={[styles.cardPagerDot,page===1&&styles.cardPagerDotActive]}/>
              </View><Text style={styles.cardSwipeHint}>SWIPE · RESEARCH DETAILS</Text></View>
            </View>
            <View style={{flexDirection:"row",alignItems:"center",gap:8,marginTop:9,marginLeft:48,flexWrap:"wrap"}}>
              <View accessibilityRole="tablist" accessibilityLabel={item.name+" research mode"} style={{flexDirection:"row",alignItems:"center",gap:3,padding:3,borderRadius:999,borderWidth:1,borderColor:"#244B33",backgroundColor:"#14231B"}}>
                {(["live","backtest"] as const).map((nextMode)=><Pressable key={nextMode} accessibilityRole="tab" accessibilityState={{selected:(viewModeBySymbol[item.symbol]||"live")===nextMode}} onPress={()=>setViewModeBySymbol((current)=>({...current,[item.symbol]:nextMode}))} style={{paddingVertical:7,paddingHorizontal:11,borderRadius:999,backgroundColor:(viewModeBySymbol[item.symbol]||"live")===nextMode?"#9DE4B0":"transparent"}}><Text style={{color:(viewModeBySymbol[item.symbol]||"live")===nextMode?"#102016":"#9AADA0",fontSize:9,fontWeight:"800"}}>{nextMode==="live"?"Live":"Backtest"}</Text></Pressable>)}
              </View>
              <Pressable onPress={()=>setAlgorithmPickerSymbol(item.symbol)} style={{paddingVertical:7,paddingHorizontal:10,borderRadius:18,borderWidth:1,borderColor:"#244B33",backgroundColor:"#14231B"}}>
                <Text style={{color:"#9DE4B0",fontSize:9,fontWeight:"800"}}>APPROACH · {activeAlgorithm?.display_name || "Vector research"} ▾</Text>
              </Pressable>
              <Modal visible={algorithmPickerSymbol===item.symbol} transparent animationType="fade" onRequestClose={()=>setAlgorithmPickerSymbol(null)}>
                <Pressable onPress={()=>setAlgorithmPickerSymbol(null)} style={{flex:1,justifyContent:"center",padding:24,backgroundColor:"#050B07D9"}}>
                  <View style={{padding:16,borderRadius:16,backgroundColor:"#14231B",gap:8}}>
                    <Text style={styles.attentionTitle}>Choose algorithm · {item.symbol}</Text>
                    {catalogue?.algorithms.filter((entry)=>entry.status==="active").map((entry)=><Pressable key={entry.algorithm_id+entry.version} onPress={()=>void selectCardAlgorithm(item,entry.algorithm_id)} style={{paddingVertical:12,paddingHorizontal:10,borderRadius:10,backgroundColor:(selectedAlgorithmBySymbol[item.engineSymbol]||"qoin-vector-baseline")===entry.algorithm_id?"#1B3827":"#101B14"}}>
                      <Text style={{color:"#EDF5EF",fontSize:11,fontWeight:"800"}}>{entry.display_name}</Text>
                      <Text style={{color:"#9AADA0",fontSize:8,marginTop:3}}>{entry.version} · {entry.execution_mode.replaceAll("_"," ")}</Text>
                    </Pressable>)}
                    <Pressable onPress={()=>setAlgorithmPickerSymbol(null)} style={{padding:10,alignItems:"center"}}><Text style={{color:"#9AADA0",fontSize:10}}>Cancel</Text></Pressable>
                  </View>
                </Pressable>
              </Modal>
              <Pressable onPress={()=>openInstrument(item)} style={{paddingVertical:8,paddingHorizontal:11,borderRadius:10,borderWidth:1,borderColor:"#477653",backgroundColor:"#1B3827"}}><Text style={{color:"#9DE4B0",fontSize:9,fontWeight:"800"}}>Inspect mechanics ↗</Text></Pressable>
              {mode==="Explore"?<Pressable onPress={()=>toggle(item.symbol)} style={styles.addButton}><Text style={styles.addText}>＋ Add to archive</Text></Pressable>:null}
            </View>
          </View>;
        }) : <View style={styles.empty}><Text style={styles.emptyTitle}>{mode==="Archive"&&!firebaseUser?"Your private research space":"Nothing here yet."}</Text><Text style={styles.emptyCopy}>{mode==="Archive"&&!firebaseUser?"Your saved instruments and research are kept private to your account. Explore remains open while your collection stays private.":mode==="Archive"?"Explore instruments and save the ones you want to follow.":"Try another name or market."}</Text></View>}

        <DemoInstrumentCollection title={mode === "Archive" ? "Sample archive" : "Explore examples"} items={mode === "Archive" ? DEMO_ARCHIVE : DEMO_EXPLORE} />

        {mode === "Explore" ? <View style={styles.newsSection}>
          <Text style={styles.kicker}>GLOBAL FINANCIAL INTELLIGENCE</Text><Text style={styles.newsTitle}>News & macro events</Text>
          <Text style={styles.noteCopy}>Provider-attributed headlines with publication timestamps and original links.</Text>
          <View style={styles.filters}>{["general", "forex", "crypto", "merger"].map((category) => <Pressable key={category} onPress={() => setNewsCategory(category)} style={[styles.filter, newsCategory === category && styles.filterActive]}><Text style={[styles.filterText, newsCategory === category && styles.filterTextActive]}>{category}</Text></Pressable>)}</View>
          {news.length ? news.map((item) => <Pressable key={String(item.id)} style={styles.newsItem} onPress={() => Linking.openURL(item.url).catch(() => undefined)}>
            <Text style={styles.newsMeta}>{item.source} · {item.published_at_ms ? new Date(item.published_at_ms).toLocaleString() : "Timestamp unavailable"}</Text>
            <Text style={styles.newsHeadline}>{item.headline}</Text><Text style={styles.newsSummary} numberOfLines={3}>{item.summary}</Text>
          </Pressable>) : <Text style={styles.noteCopy}>{newsStatus === "loading" ? "Loading sourced headlines…" : newsStatus + ". Configure FINNHUB_API_KEY on the backend. No placeholder headlines are generated."}</Text>}
        </View> : null}
        {mode === "Explore" ? <View style={styles.macroSection}>
          <Text style={styles.kicker}>UPCOMING CATALYSTS</Text><Text style={styles.newsTitle}>Economic calendar</Text>
          <Text style={styles.noteCopy}>Scheduled releases, with actual, estimate and previous values where published.</Text>
          {macroEvents.length ? macroEvents.map((item,index) => <View key={item.time + item.country + item.event + index} style={styles.macroItem}>
            <Text style={styles.newsHeadline}>{item.event}</Text><Text style={styles.newsMeta}>{item.country} · {item.time} · {item.impact || "Impact not supplied"}</Text>
            <View style={styles.macroValues}><Text style={styles.newsMeta}>Actual: {item.actual ?? "—"}</Text><Text style={styles.newsMeta}>Estimate: {item.estimate ?? "—"}</Text><Text style={styles.newsMeta}>Previous: {item.previous ?? "—"}</Text></View>
          </View>) : <Text style={styles.noteCopy}>{calendarStatus === "loading" ? "Loading economic calendar…" : calendarStatus + ". Configure FINNHUB_API_KEY to load macro events. No event dates are fabricated."}</Text>}
        </View> : null}

        <Text style={styles.footer}>QOIN · RESEARCH MODE · NO LIVE EXECUTION</Text>
      </ScrollView>

      <Modal visible={accountOpen} transparent animationType="fade" onRequestClose={() => setAccountOpen(false)}>
        <Pressable style={styles.accountShade} onPress={() => setAccountOpen(false)}><Pressable style={styles.accountSheet} onPress={(event) => event.stopPropagation()}>
          <View style={styles.accountIdentity}><View style={styles.accountAvatar}>{(avatarUrl || firebaseUser?.photoURL) ? <Image source={{ uri: avatarUrl || firebaseUser?.photoURL || "" }} style={styles.accountAvatarImage} /> : <Text style={styles.avatarText}>{(firebaseUser?.displayName || firebaseUser?.email || "Q").slice(0,1).toUpperCase()}</Text>}</View><View style={{ flex: 1 }}><Text style={styles.accountName}>{firebaseUser?.displayName || (firebaseUser ? "Qoin member" : "Guest")}</Text><Text style={styles.accountEmail}>{firebaseUser?.email || (firebaseUser ? "Signed in" : "Browse Qoin without an account")}</Text></View></View>
          {firebaseUser ? <>
            <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); setProfileOpen(true); }}><Text style={styles.accountActionText}>Profile</Text></Pressable>
            <Pressable style={styles.accountAction} onPress={() => { setAccountOpen(false); setNotificationsOpen(true); }}><Text style={styles.accountActionText}>Notifications {unreadNotifications ? "· " + unreadNotifications + " unread" : ""}</Text></Pressable>
            <Pressable style={styles.accountAction} disabled={avatarBusy} onPress={() => void chooseAvatar()}><Text style={styles.accountActionText}>{avatarBusy ? "Uploading picture…" : "Change profile picture"}</Text></Pressable>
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
          <View style={styles.profileIdentity}><View style={styles.profileAvatar}>{(avatarUrl || firebaseUser?.photoURL) ? <Image source={{ uri: avatarUrl || firebaseUser?.photoURL || "" }} style={styles.accountAvatarImage} /> : <Text style={styles.avatarText}>{(firebaseUser?.displayName || firebaseUser?.email || "Q").slice(0,1).toUpperCase()}</Text>}</View><View style={{ flex: 1 }}><Text style={styles.accountName}>{firebaseUser?.displayName || "Qoin member"}</Text><Text style={styles.accountEmail}>{firebaseUser?.email || ""}</Text></View></View>
          <Text style={styles.profileUidLabel}>FIREBASE USER ID</Text><Text selectable style={styles.profileUid}>{firebaseUser?.uid || ""}</Text>
          <View style={{marginHorizontal:14,marginBottom:12,padding:12,borderRadius:12,borderWidth:1,borderColor:"#244B33",backgroundColor:"#101B14",gap:9}}>
            <Text style={{color:"#9DE4B0",fontSize:8,fontWeight:"800",letterSpacing:1}}>DEMO PROFILE · NOT ACCOUNT DATA</Text><Text style={{color:"#EDF5EF",fontSize:13,fontWeight:"800"}}>{DEMO_PROFILE.name} · {DEMO_PROFILE.handle}</Text><Text style={{color:"#9AADA0",fontSize:9,lineHeight:14}}>{DEMO_PROFILE.bio}</Text>
            <View style={{flexDirection:"row",gap:7}}>{DEMO_PROFILE.stats.map((item)=><View key={item.label} style={{flex:1,padding:8,borderRadius:8,backgroundColor:"#14231B"}}><Text style={{color:"#9DE4B0",fontSize:15,fontWeight:"800"}}>{item.value}</Text><Text style={{color:"#9AADA0",fontSize:7}}>{item.label}</Text></View>)}</View>
            <Text style={{color:"#EDF5EF",fontSize:9,fontWeight:"800"}}>Research interests</Text><Text style={{color:"#B4C5B8",fontSize:9,lineHeight:14}}>{DEMO_PROFILE.interests.join(" · ")}</Text>
            {DEMO_PROFILE.activity.map((item)=><View key={item.title} style={{paddingTop:7,borderTopWidth:1,borderTopColor:"#244B33",gap:2}}><Text style={{color:"#9DE4B0",fontSize:7}}>{item.time} · SAMPLE ACTIVITY</Text><Text style={{color:"#EDF5EF",fontSize:9,fontWeight:"700"}}>{item.title}</Text><Text style={{color:"#9AADA0",fontSize:8}}>{item.detail}</Text></View>)}
            <Text style={{color:"#819789",fontSize:8,lineHeight:13}}>{DEMO_CONTENT_NOTICE}</Text>
          </View>
          <View style={{padding:12,borderRadius:12,borderWidth:1,borderColor:"#244B33",backgroundColor:"#101B14",gap:8}}>
            <Text style={{color:"#9DE4B0",fontSize:9,fontWeight:"800",letterSpacing:1}}>ACCOUNT PREFERENCES</Text>
            <Text style={{color:"#EDF5EF",fontSize:12,fontWeight:"800"}}>Research notifications</Text>
            {notificationPreferences ? ([
              ["market_alerts","Market research updates","Changes affecting saved instruments"],
              ["security_alerts","Security alerts","Important account and access events"],
              ["system_alerts","System updates","Service availability and platform notices"],
            ] as Array<[keyof QoinNotificationPreferences,string,string]>).map(([key,label,description])=><Pressable key={key} onPress={()=>void changeNotificationPreference(key,!notificationPreferences[key])} style={{flexDirection:"row",alignItems:"center",justifyContent:"space-between",gap:10,paddingVertical:8,borderTopWidth:1,borderTopColor:"#244B33"}}><View style={{flex:1,gap:2}}><Text style={{color:"#D7E5DA",fontSize:10,fontWeight:"700"}}>{label}</Text><Text style={{color:"#819789",fontSize:8}}>{description}</Text></View><Text style={{color:notificationPreferences[key]?"#9DE4B0":"#9AADA0",fontSize:9,fontWeight:"800"}}>{notificationPreferences[key]?"ON":"OFF"}</Text></Pressable>) : <Text style={{color:"#9AADA0",fontSize:9}}>{notificationPreferencesStatus}</Text>}
            {notificationPreferences ? <Text style={{color:"#819789",fontSize:8}}>{notificationPreferencesStatus}</Text> : null}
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
        {selected ? <SafeAreaView style={styles.modalShade}><View style={styles.modalCard}>
          <View style={styles.modalHeader}><View><Text style={styles.kicker}>{selectedMode === "backtest" ? "BACKTEST ARENA" : "INSTRUMENT SPACE"}</Text><Text style={styles.modalTitle}>{selectedMode === "backtest" ? selected.name + " · Backtest" : selected.name}</Text><Text style={styles.assetMeta}>{selected.symbol} · {selected.market}</Text></View><View style={{ flexDirection: "row", alignItems: "center", gap: 7 }}><Pressable onPress={() => setViewModeBySymbol((current) => ({ ...current, [selected.symbol]: selectedMode === "live" ? "backtest" : "live" }))} style={{ paddingVertical: 8, paddingHorizontal: 10, borderRadius: 9, backgroundColor: "#eaf1ff" }}><Text style={{ color: "#9DE4B0", fontSize: 9, fontWeight: "800" }}>{selectedMode === "live" ? "Backtest" : "Live"}</Text></Pressable><Pressable onPress={() => setSelected(null)} style={styles.close}><Text style={styles.closeText}>×</Text></Pressable></View></View>
          <ScrollView contentContainerStyle={styles.modalContent}>
            <View style={{ padding: 14, borderRadius: 14, borderWidth: 1, borderColor: "#244B33", backgroundColor: "#14231B", gap: 8 }}>
              <Text style={styles.kicker}>UNDERSTAND THIS INSTRUMENT</Text>
              <Text style={{ color: "#EDF5EF", fontSize: 12, lineHeight: 18 }}>{selected.detail || "A plain-language description has not been published in the instrument registry yet."}</Text>
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
                <View style={{ flex: 1, minWidth: 125 }}><Text style={styles.cardMetaLabel}>LATEST OBSERVED PRICE</Text><Text style={{ color: "#EDF5EF", fontSize: 12, fontWeight: "800" }}>{marketState?.last_price?.toLocaleString(undefined,{maximumFractionDigits:8}) ?? "—"}</Text></View>
                <View style={{ flex: 1, minWidth: 125 }}><Text style={styles.cardMetaLabel}>PROVIDER STATE</Text><Text style={{ color: "#EDF5EF", fontSize: 12, fontWeight: "800" }}>{selected.providerStatus || "Not reported"}</Text></View>
                <View style={{ flex: 1, minWidth: 125 }}><Text style={styles.cardMetaLabel}>LAST SOURCE EVENT</Text><Text style={{ color: "#EDF5EF", fontSize: 11 }}>{lastEvent?.ts_ms ? new Date(lastEvent.ts_ms).toLocaleString() : "Not available"}</Text></View>
              </View>
              <Text style={{ color: "#9AADA0", fontSize: 9, lineHeight: 14 }}>Market observations and algorithm interpretation are separate. A research assessment is not an order or a promise of performance.</Text>
            </View>
            {selectedMode === "live" ? <View style={styles.mechanicsTabs}>
              {selectedAlgorithmId==="qoin-measure-ledger-v2" ? <View style={[styles.mechanicsTab,styles.mechanicsTabActive]}><Text style={styles.mechanicsTabTextActive}>V2 · Measure &amp; Ledger</Text></View> : <><Pressable accessibilityRole="tab" accessibilityState={{ selected: mechanicsTab === "vector" }} style={[styles.mechanicsTab, mechanicsTab === "vector" && styles.mechanicsTabActive]} onPress={() => setMechanicsTab("vector")}><Text style={[styles.mechanicsTabText, mechanicsTab === "vector" && styles.mechanicsTabTextActive]}>V1 · Vector</Text></Pressable>
              <Pressable accessibilityRole="tab" accessibilityState={{ selected: mechanicsTab === "sets" }} style={[styles.mechanicsTab, mechanicsTab === "sets" && styles.mechanicsTabActive]} onPress={() => setMechanicsTab("sets")}><Text style={[styles.mechanicsTabText, mechanicsTab === "sets" && styles.mechanicsTabTextActive]}>Measure Ledger</Text></Pressable></>}
            </View> : null}
            {selectedMode === "live" ? <View style={{ padding: 14, marginBottom: 12, borderRadius: 14, borderWidth: 1, borderColor: "#244B33", backgroundColor: "#101B14", gap: 9 }}>
              <Text style={{ color: "#9DE4B0", fontSize: 9, fontWeight: "800", letterSpacing: 1.5 }}>DECISION INSIGHT</Text>
              <Text style={{ color: "#EDF5EF", fontSize: 15, fontWeight: "800" }}>Stored engine assessment · {vector?.action?.toUpperCase() || "WAITING"}</Text>
              <Text style={{ color: "#B4C5B8", fontSize: 11, lineHeight: 17 }}>{vector?.reason || vectorError || "No persisted decision explanation is available yet. Qoin will not invent one."}</Text>
              <Text style={{ color: "#EDF5EF", fontSize: 11, fontWeight: "800", marginTop: 3 }}>Pressure blades · observed contributions</Text>
              <Text style={{ color: "#9AADA0", fontSize: 9, lineHeight: 14 }}>Each blade is one input’s recorded contribution to the engine assessment. Positive and negative values show its direction, not a separate prediction.</Text>
              <Text style={{ color: "#EDF5EF", fontSize: 11, fontWeight: "800", marginTop: 3 }}>What supports this assessment?</Text>
              {vector?.feature_trace?.some((feature)=>feature.directional_contribution!=null&&feature.directional_contribution>0) ? vector.feature_trace.filter((feature)=>feature.directional_contribution!=null&&feature.directional_contribution>0).sort((a,b)=>Math.abs(b.directional_contribution??0)-Math.abs(a.directional_contribution??0)).slice(0,3).map((feature) => <View key={feature.name} style={{ flexDirection: "row", justifyContent: "space-between", gap: 8, paddingVertical: 6, borderTopWidth: 1, borderTopColor: "#244B33" }}><View style={{ flex: 1, gap: 2 }}><Text style={{ color: "#B4C5B8", fontSize: 10 }}>{explainQoinFeature(feature.name)}</Text><Text style={{ color: "#819789", fontSize: 8 }}>{feature.name.replaceAll("_", " ")} · observed {feature.raw_value.toFixed(4)}</Text></View><Text style={{ color: "#9DE4B0", fontSize: 10 }}>{feature.directional_contribution?.toFixed(4) ?? "Not reported"}</Text></View>) : <Text style={{ color: "#9AADA0", fontSize: 10 }}>No positive feature contributions were returned.</Text>}
              <Text style={{ color: "#EDF5EF", fontSize: 11, fontWeight: "800", marginTop: 3 }}>What conflicts with it?</Text>
              {vector?.feature_trace?.some((feature)=>feature.directional_contribution!=null&&feature.directional_contribution<0) ? vector.feature_trace.filter((feature)=>feature.directional_contribution!=null&&feature.directional_contribution<0).sort((a,b)=>Math.abs(b.directional_contribution??0)-Math.abs(a.directional_contribution??0)).slice(0,3).map((feature) => <View key={feature.name} style={{ flexDirection: "row", justifyContent: "space-between", gap: 8, paddingVertical: 6, borderTopWidth: 1, borderTopColor: "#244B33" }}><View style={{ flex: 1, gap: 2 }}><Text style={{ color: "#B4C5B8", fontSize: 10 }}>{explainQoinFeature(feature.name)}</Text><Text style={{ color: "#819789", fontSize: 8 }}>{feature.name.replaceAll("_", " ")} · observed {feature.raw_value.toFixed(4)}</Text></View><Text style={{ color: "#D9BD84", fontSize: 10 }}>{feature.directional_contribution?.toFixed(4) ?? "Not reported"}</Text></View>) : <Text style={{ color: "#9AADA0", fontSize: 10 }}>No negative feature contributions were returned.</Text>}
              <Text style={{ color: "#EDF5EF", fontSize: 11, fontWeight: "800", marginTop: 3 }}>Data availability and risk checks</Text>
              {vector?.data_coverage && Object.keys(vector.data_coverage).length ? Object.entries(vector.data_coverage).filter(([, available]) => typeof available === "boolean").map(([name, available]) => <View key={name} style={{ flexDirection: "row", justifyContent: "space-between", gap: 8 }}>
                <Text style={{ color: "#9AADA0", fontSize: 9 }}>{name.replaceAll("_", " ")}</Text><Text style={{ color: available ? "#9DE4B0" : "#D9BD84", fontSize: 9 }}>{available ? "Available" : "Missing"}</Text>
              </View>) : <Text style={{ color: "#9AADA0", fontSize: 10 }}>Data coverage was not reported for this decision, so completeness cannot be confirmed.</Text>}
              <Text style={{ color: "#819789", fontSize: 9, lineHeight: 14 }}>This is recorded research output, not an order or a promise of future performance. Review source freshness and missing inputs before acting.</Text>
            </View> : null}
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
                  <Rect x="0" y="0" width="100" height="100" fill="#0E1612" />
                  {Array.from({ length: 9 }, (_, i) => <Line key={"bg-v-" + i} x1={i * 12.5} y1="0" x2={i * 12.5} y2="100" stroke="#244B33" strokeWidth=".4" />)}
                  {Array.from({ length: 9 }, (_, i) => <Line key={"bg-h-" + i} x1="0" y1={i * 12.5} x2="100" y2={i * 12.5} stroke="#244B33" strokeWidth=".4" />)}
                  <Line x1="10" y1="8" x2="10" y2="90" stroke="#819789" strokeWidth=".7" /><Line x1="10" y1="90" x2="94" y2="90" stroke="#819789" strokeWidth=".7" />
                  {vectorPoints.length > 1 ? <Polyline points={trajectoryPoints} fill="none" stroke="#9DE4B0" strokeWidth="1.2" /> : null}
                  {vector?.decision_vector ? <><Line x1="10" y1="90" x2={vectorX} y2={vectorY} stroke="#9DE4B0" strokeWidth="1.8" /><Circle cx={vectorX} cy={vectorY} r="3.8" fill="#9DE4B0" stroke="#0E1612" strokeWidth="1.2" /></> : <SvgText x="50" y="50" fill="#9AADA0" fontSize="5" textAnchor="middle">NO VECTOR YET</SvgText>}
                </Svg>
              </View>
              <Text style={styles.mapCopy}>Horizontal · bullish component. Vertical · bearish component. {vectorHistory.length} persisted decisions.</Text>
              <FeatureSpace decision={vector} />
              {vector ? <DecisionTracePanel decision={vector} /> : <Text style={styles.disclaimer}>{vectorError || "No persisted vector is available yet; the authoritative seven-force Rust engine has not emitted a decision yet."}</Text>}
              <MobileResearchLedger decision={vector} history={vectorHistory} events={rawEvents} />
              </>}
              <MobileSetLedgerPanel ledger={setLedger} status={setLedgerStatus} />
              <MobileBacktestPanel symbol={selected.engineSymbol} venue={selected.engineVenue} algorithmId={selectedAlgorithmId} algorithmVersion={selectedAlgorithm?.version||(selectedAlgorithmId==="qoin-measure-ledger-v2"?"measure-ledger-v2":"edge-map-v1")} algorithmName={selectedAlgorithm?.display_name||selectedAlgorithmId} />
            </View> : selectedAlgorithmId==="qoin-measure-ledger-v2" ? <><MobileMeasureLedgerDecisionPanel decision={vector} /><MobileSetLedgerPanel ledger={setLedger} status={setLedgerStatus} /></> : mechanicsTab === "vector" ? <>
            <Text style={styles.mapTitle}>Vector space · seven engine dimensions</Text><Text style={styles.mapCopy}>2D projection of actual normalized R⁷ feature state with attention interactions.</Text>
            <MobileVectorSpaceMechanics decision={vector} marketState={marketState} lastEvent={lastEvent} marketVector={marketVector} history={vectorHistory} />
            <Text style={styles.mapTitle}>Resultant decision space</Text><Text style={styles.mapCopy}>Persisted bullish and bearish output vector and its historical trajectory.</Text>
            <View style={styles.mapWrap}>
              <Svg viewBox="0 0 100 100" width="100%" height={270}>
                <Rect x="0" y="0" width="100" height="100" fill="#101B14" />
                {Array.from({ length: 9 }, (_, i) => <Line key={`v${i}`} x1={i * 12.5} y1="0" x2={i * 12.5} y2="100" stroke="#EDF3FF" strokeWidth=".4" />)}
                {Array.from({ length: 9 }, (_, i) => <Line key={`h${i}`} x1="0" y1={i * 12.5} x2="100" y2={i * 12.5} stroke="#EDF3FF" strokeWidth=".4" />)}
                <Line x1="10" y1="8" x2="10" y2="90" stroke="#9DE4B0" strokeWidth=".7" /><Line x1="10" y1="90" x2="94" y2="90" stroke="#9DE4B0" strokeWidth=".7" />
                {vectorPoints.length > 1 ? <Polyline points={trajectoryPoints} fill="none" stroke="#9DE4B0" strokeWidth="1.1" /> : null}
                {vector?.decision_vector ? <><Line x1="10" y1="90" x2={vectorX} y2={vectorY} stroke="#9DE4B0" strokeWidth="1.8" /><Circle cx={vectorX} cy={vectorY} r="3.8" fill="#9DE4B0" stroke="#FFFFFF" strokeWidth="1.2" /></> : null}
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
                        return <View key={columnName} style={[styles.attentionCell, { backgroundColor: `rgba(112,217,157,${0.08 + weight * 0.82})` }]}>
                          <Text style={[styles.attentionValue, { color: "#EDF5EF" }]}>{weight.toFixed(2)}</Text>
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
        </View></SafeAreaView> : null}
      </Modal>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  tracePanel: { gap: 10, padding: 13, borderRadius: 16, borderWidth: 0, borderColor: "transparent", backgroundColor: "#14231B" },
  mechanicsTabs: { flexDirection: "row", gap: 6, padding: 6, marginBottom: 12, borderRadius: 13, borderWidth: 0, borderColor: "transparent", backgroundColor: "#14231B" },
  mechanicsTab: { flex: 1, minHeight: 36, alignItems: "center", justifyContent: "center", borderRadius: 9 },
  mechanicsTabActive: { backgroundColor: "#1B3827" },
  mechanicsTabText: { color: "#9AADA0", fontSize: 10, fontWeight: "700" },
  mechanicsTabTextActive: { color: "#9DE4B0" },
  mechanicsSetView: { gap: 13 },
  setOverlap: { flexDirection: "row", alignItems: "center", gap: 7, padding: 12, borderRadius: 11, borderWidth: 0, borderColor: "transparent", backgroundColor: "#101B14" },
  setVenn: { alignItems: "center", gap: 5, padding: 10, borderRadius: 11, borderWidth: 0, borderColor: "transparent", backgroundColor: "#101B14" },
  setVennUnion: { flexDirection: "row", alignItems: "center", gap: 8 },
  setOverlapSide: { flex: 1, alignItems: "center", gap: 4 },
  setOverlapMiddle: { flex: 1.1, alignItems: "center", gap: 4, paddingHorizontal: 6, borderLeftWidth: 1, borderRightWidth: 1, borderColor: "transparent" },
  setOverlapCount: { color: "#9DE4B0", fontSize: 18, fontWeight: "800" },
  vectorOutputBridge: { flexDirection: "row", gap: 10, padding: 12, borderRadius: 11, backgroundColor: "#14231B", borderWidth: 0, borderColor: "transparent" },
  mobileBacktest: { gap: 11, padding: 13, borderRadius: 15, borderWidth: 0, borderColor: "transparent", backgroundColor: "#14231B" },
  backtestInputs: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  backtestInputWrap: { flexGrow: 1, flexBasis: "30%", minWidth: 85, gap: 5 },
  backtestInput: { borderWidth: 1, borderColor: "#244B33", borderRadius: 9, paddingHorizontal: 9, paddingVertical: 7, color: "#EDF5EF", backgroundColor: "#101B14", fontSize: 12 },
  backtestRun: { alignItems: "center", paddingVertical: 11, borderRadius: 22, backgroundColor: "#9DE4B0" },
  backtestDisabled: { opacity: 0.55 },
  backtestRunText: { color: "#0E1612", fontWeight: "800", fontSize: 11 },
  backtestMetrics: { flexDirection: "row", flexWrap: "wrap", gap: 7 },
  backtestMetric: { width: "48%", gap: 4, padding: 9, borderRadius: 9, backgroundColor: "#14231B" },
  backtestFill: { paddingVertical: 8, borderBottomWidth: 0, borderBottomColor: "transparent", gap: 4 },
  traceSource: { gap: 4, padding: 10, borderRadius: 10, backgroundColor: "#14231B" },
  traceValue: { color: "#EDF5EF", fontSize: 10, fontWeight: "700" },
  traceTableRow: { flexDirection: "row", borderBottomWidth: 0, borderBottomColor: "transparent" },
  traceCell: { width: 104, paddingHorizontal: 7, paddingVertical: 8, color: "#B4C5B8", fontSize: 8 },
  traceHead: { color: "#EDF5EF", fontWeight: "800", backgroundColor: "#14231B" },
  traceGateGrid: { flexDirection: "row", flexWrap: "wrap", gap: 7 },
  traceGate: { width: "48%", gap: 4, padding: 9, borderRadius: 9, backgroundColor: "#14231B" },
  traceSubhead: { color: "#EDF5EF", fontSize: 10, fontWeight: "800", marginTop: 5 },
  traceJson: { color: "#B4C5B8", backgroundColor: "#101B14", padding: 9, borderRadius: 9, fontSize: 8, lineHeight: 12 },

  screen: { flex: 1, backgroundColor: "#0E1612" },
  topActions: { flexDirection: "row", alignItems: "center", gap: 10 },
  notificationButton: { width: 32, height: 32, borderRadius: 16, backgroundColor: "transparent", alignItems: "center", justifyContent: "center" },
  notificationGlyph: { color: "#9DE4B0", fontSize: 18 },
  notificationBadge: { position: "absolute", right: -5, top: -5, minWidth: 16, height: 16, paddingHorizontal: 3, borderRadius: 8, backgroundColor: "#9DE4B0", alignItems: "center", justifyContent: "center" },
  notificationBadgeText: { color: "#0E1612", fontSize: 7, fontWeight: "800" },
  notificationModal: { maxHeight: "88%", backgroundColor: "#14231B", borderTopLeftRadius: 16, borderTopRightRadius: 16, overflow: "hidden" },
  notificationActions: { flexDirection: "row", justifyContent: "flex-end", gap: 18, paddingHorizontal: 18, paddingVertical: 10, borderBottomWidth: 0, borderBottomColor: "transparent" },
  notificationActionText: { color: "#9DE4B0", fontSize: 10, fontWeight: "700" },
  notificationContent: { padding: 14 },
  notificationItem: { paddingVertical: 12, borderBottomWidth: 0, borderBottomColor: "transparent" },
  notificationRead: { opacity: 0.6 },
  notificationMeta: { color: "#9AADA0", fontSize: 8, fontWeight: "800" },
  notificationTitle: { color: "#EDF5EF", fontSize: 11, fontWeight: "800", marginTop: 6 },
  notificationBody: { color: "#9AADA0", fontSize: 9, lineHeight: 14, marginTop: 4 },
  notificationPayload: { color: "#9AADA0", fontSize: 7, lineHeight: 11, marginTop: 7 },

  content: { paddingHorizontal: 17, paddingTop: 102, paddingBottom: 100 },
  topline: { position: "absolute", top: 0, left: 0, right: 0, zIndex: 12, height: 60, flexDirection: "row", alignItems: "center", justifyContent: "space-between", backgroundColor: "#101B14" },
  marketStrip: { position: "absolute", top: 60, left: 0, right: 0, zIndex: 11, height: 42, justifyContent: "center", backgroundColor: "#101B14" },
  marketStripContent: { paddingHorizontal: 17, alignItems: "center", gap: 8 },
  marketChip: { minHeight: 30, justifyContent: "center", paddingHorizontal: 6, paddingVertical: 4, borderBottomWidth: 1.5, borderBottomColor: "transparent", borderRadius: 0, backgroundColor: "transparent" },
  marketChipActive: { borderBottomColor: "#9DE4B0", backgroundColor: "transparent" },
  marketChipText: { color: "#9AADA0", fontSize: 10, fontWeight: "500" },
  marketChipTextActive: { color: "#9DE4B0" },
  brand: { color: "#9DE4B0", fontSize: 15, fontWeight: "700", letterSpacing: -0.3 },
  avatar: { width: 28, height: 28, borderRadius: 14, backgroundColor: "#14231B", alignItems: "center", justifyContent: "center" },
  avatarText: { color: "#9DE4B0", fontWeight: "800" },
  avatarImage: { width: 28, height: 28, borderRadius: 14 },
  accountShade: { flex: 1, justifyContent: "flex-start", alignItems: "flex-end", paddingTop: 58, paddingHorizontal: 16, backgroundColor: "#000000B8" },
  accountSheet: { width: 270, padding: 12, borderRadius: 12, backgroundColor: "#14231B" },
  accountIdentity: { flexDirection: "row", alignItems: "center", gap: 10, padding: 9, marginBottom: 4 },
  accountAvatar: { width: 38, height: 38, borderRadius: 19, backgroundColor: "#14231B", alignItems: "center", justifyContent: "center", overflow: "hidden" },
  accountAvatarImage: { width: 38, height: 38, borderRadius: 19 },
  accountName: { color: "#EDF5EF", fontSize: 12, fontWeight: "800" },
  accountEmail: { color: "#9AADA0", fontSize: 9, marginTop: 3 },
  accountAction: { paddingVertical: 12, paddingHorizontal: 10, borderRadius: 11 },
  accountActionText: { color: "#B4C5B8", fontSize: 11, fontWeight: "600" },
  profileModal: { width: "100%", paddingBottom: 20, borderTopLeftRadius: 21, borderTopRightRadius: 21, backgroundColor: "#14231B", overflow: "hidden" },
  profileIdentity: { flexDirection: "row", alignItems: "center", gap: 11, paddingHorizontal: 18, paddingVertical: 16 },
  profileAvatar: { width: 44, height: 44, borderRadius: 22, backgroundColor: "#14231B", alignItems: "center", justifyContent: "center", overflow: "hidden" },
  profileUidLabel: { color: "#9AADA0", fontSize: 8, fontWeight: "800", letterSpacing: 1, paddingHorizontal: 18, marginTop: 8 },
  profileUid: { color: "#B4C5B8", fontSize: 9, paddingHorizontal: 18, paddingTop: 6, paddingBottom: 15 },
  hero: { paddingTop: 24, paddingBottom: 25 },
  kicker: { color: "#9DE4B0", fontSize: 9, fontWeight: "800", letterSpacing: 1.5, marginBottom: 7 },
  heroTitle: { color: "#EDF5EF", fontSize: 42, lineHeight: 46, fontWeight: "800", letterSpacing: -1.7 },
  blue: { color: "#9DE4B0" },
  heroCopy: { color: "#9AADA0", fontSize: 12, lineHeight: 18, marginTop: 10, maxWidth: 300 },
  headingRow: { flexDirection: "row", alignItems: "flex-end", justifyContent: "space-between", marginBottom: 16 },
  heading: { color: "#EDF5EF", fontSize: 24, fontWeight: "800", letterSpacing: -.5 },
  subheading: { color: "#9AADA0", fontSize: 10, marginTop: 4 },
  count: { color: "#9AADA0", fontSize: 8, fontWeight: "800", letterSpacing: 1 },
  exchangePicker: { marginBottom: 12, padding: 11, borderWidth: 0, borderRadius: 12, backgroundColor: "#14231B", gap: 7 },
  exchangeChips: { flexDirection: "row", gap: 6, paddingVertical: 4 },
  exchangeChip: { paddingHorizontal: 10, paddingVertical: 7, borderWidth: 1, borderColor: "#244B33", borderRadius: 18, backgroundColor: "#101B14" },
  exchangeChipActive: { borderColor: "#9DE4B0", backgroundColor: "#14231B" },
  exchangeChipText: { color: "#9AADA0", fontSize: 9, fontWeight: "600" },
  exchangeChipTextActive: { color: "#9DE4B0" },
  exchangeReset: { alignSelf: "flex-end", color: "#9DE4B0", fontSize: 9, fontWeight: "700", paddingVertical: 3 },
  search: { height: 42, flexDirection: "row", alignItems: "center", borderWidth: 0, borderColor: "transparent", borderRadius: 8, backgroundColor: "#14231B", paddingHorizontal: 12, marginBottom: 12 },
  searchIcon: { color: "#9AADA0", fontSize: 21, marginRight: 8 },
  searchInput: { flex: 1, color: "#EDF5EF", fontSize: 12, paddingVertical: 0 },
  filters: { flexDirection: "row", flexWrap: "wrap", gap: 7, marginBottom: 14 },
  filter: { borderWidth: 0, borderColor: "transparent", borderRadius: 18, paddingVertical: 6, paddingHorizontal: 11, backgroundColor: "#14231B" },
  filterActive: { borderColor: "transparent", backgroundColor: "#14231B" },
  filterText: { color: "#9AADA0", fontSize: 10, fontWeight: "600" },
  filterTextActive: { color: "#9DE4B0" },
  coverageSection: { marginTop: 8, marginBottom: 18, paddingTop: 15, borderTopWidth: 0, borderTopColor: "transparent", borderBottomWidth: 0, borderBottomColor: "transparent", paddingBottom: 14 },
  coverageHeading: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8, marginBottom: 11 },
  coverageHeadingCopy: { flex: 1 },
  coverageSubheading: { color: "#9AADA0", fontSize: 9, lineHeight: 14, marginTop: 3 },
  coverageStatus: { color: "#9DE4B0", backgroundColor: "#14231B", borderRadius: 14, overflow: "hidden", paddingHorizontal: 8, paddingVertical: 5, fontSize: 8, fontWeight: "800" },
  coverageCard: { padding: 12, backgroundColor: "#14231B", borderWidth: 0, borderColor: "transparent", borderRadius: 12, marginBottom: 8 },
  coverageCardTop: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  coverageName: { color: "#EDF5EF", fontSize: 12, fontWeight: "800" },
  coverageTag: { color: "#9AADA0", fontSize: 8, textTransform: "uppercase" },
  coveragePrimary: { color: "#9DE4B0", fontSize: 23, fontWeight: "800", marginVertical: 8 },
  coverageUnit: { color: "#9AADA0", fontSize: 9, fontWeight: "500" },
  coverageLine: { color: "#B4C5B8", fontSize: 9, lineHeight: 14, marginTop: 4 },
  coverageNote: { color: "#9AADA0", fontSize: 9, lineHeight: 14, marginTop: 8 },
  coverageDisclaimer: { color: "#9AADA0", fontSize: 9, lineHeight: 14, marginTop: 5 },
  card: { padding: 14, backgroundColor: "#14231B", borderWidth: 0, borderColor: "transparent", borderRadius: 8, marginBottom: 9, shadowColor: "#000", shadowOpacity: 0, shadowRadius: 0, shadowOffset: { width: 0, height: 0 }, elevation: 0 },
  cardMain: { flexDirection: "row", alignItems: "center" },
  assetMark: { width: 37, height: 37, borderRadius: 12, alignItems: "center", justifyContent: "center" },
  assetMarkText: { color: "#FFFFFF", fontWeight: "800", fontSize: 15 },
  assetCopy: { flex: 1, marginLeft: 11 },
  assetName: { color: "#EDF5EF", fontSize: 13, fontWeight: "700" },
  assetMeta: { color: "#9AADA0", fontSize: 10, marginTop: 4 },
  arrow: { color: "#9AADA0", fontSize: 17 },
  detail: { color: "#9AADA0", fontSize: 10, marginTop: 12 },
  providerLine: { color: "#9AADA0", fontSize: 8, marginTop: 4 },
  cardLiveRow: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", marginTop: 8 },
  cardLivePrice: { color: "#EDF5EF", fontSize: 12, fontWeight: "700", fontVariant: ["tabular-nums"] },
  cardLiveDecision: { color: "#9DE4B0", fontSize: 8, fontWeight: "800" },
  addButton: { marginTop: 12, alignSelf: "flex-start", paddingVertical: 5 },
  addText: { color: "#9DE4B0", fontSize: 10, fontWeight: "700" },
  empty: { padding: 28, borderWidth: 0, borderStyle: "dashed", borderColor: "transparent", borderRadius: 14, alignItems: "center" },
  emptyTitle: { color: "#EDF5EF", fontSize: 13, fontWeight: "700" },
  emptyCopy: { color: "#9AADA0", fontSize: 10, textAlign: "center", marginTop: 6 },
  note: { marginTop: 15, padding: 14, borderWidth: 0, borderColor: "transparent", borderRadius: 12, backgroundColor: "#14231B" },
  newsSection: { marginTop: 23, paddingTop: 18, borderTopWidth: 0, borderTopColor: "transparent" },
  macroSection: { marginTop: 20, paddingTop: 17, borderTopWidth: 0, borderTopColor: "transparent" },
  macroItem: { padding: 11, borderWidth: 0, borderColor: "transparent", borderRadius: 10, backgroundColor: "#14231B", marginBottom: 7 },
  macroValues: { flexDirection: "row", flexWrap: "wrap", justifyContent: "space-between", gap: 8, marginTop: 7 },
  newsTitle: { color: "#EDF5EF", fontSize: 19, fontWeight: "800", marginBottom: 5 },
  newsItem: { padding: 12, backgroundColor: "#14231B", borderWidth: 0, borderColor: "transparent", borderRadius: 11, marginBottom: 8 },
  newsMeta: { color: "#9AADA0", fontSize: 8 },
  newsHeadline: { color: "#EDF5EF", fontSize: 12, fontWeight: "700", lineHeight: 17, marginTop: 7 },
  newsSummary: { color: "#9AADA0", fontSize: 10, lineHeight: 15, marginTop: 5 },
  noteTitle: { color: "#B4C5B8", fontSize: 11, fontWeight: "700" },
  noteCopy: { color: "#9AADA0", fontSize: 10, lineHeight: 15, marginTop: 5 },
  footer: { color: "#9AADA0", fontSize: 8, fontWeight: "700", letterSpacing: 1, textAlign: "center", marginTop: 25 },
  modalShade: { flex: 1, justifyContent: "flex-start", backgroundColor: "#14231B" },
  modalCard: { flex: 1, width: "100%", height: "100%", maxHeight: "100%", backgroundColor: "#14231B", borderRadius: 0, overflow: "hidden" },
  modalHeader: { flexDirection: "row", justifyContent: "space-between", alignItems: "flex-start", padding: 19, borderBottomWidth: 0, borderBottomColor: "transparent" },
  modalTitle: { color: "#EDF5EF", fontSize: 22, fontWeight: "800" },
  close: { width: 31, height: 31, borderRadius: 16, backgroundColor: "#14231B", alignItems: "center", justifyContent: "center" },
  closeText: { color: "#B4C5B8", fontSize: 20 },
  modalContent: { paddingHorizontal: 18, paddingTop: 15, paddingBottom: 18 },
  mapTitle: { color: "#B4C5B8", fontSize: 12, fontWeight: "700" },
  mapCopy: { color: "#9AADA0", fontSize: 10, marginTop: 4 },
  mapWrap: { width: "100%", marginTop: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 12, overflow: "hidden" },
  legend: { flexDirection: "row", flexWrap: "wrap", justifyContent: "center", gap: 12, marginVertical: 14 },
  legendItem: { flexDirection: "row", alignItems: "center", gap: 5 },
  legendDot: { width: 7, height: 7, borderRadius: 4 },
  legendText: { color: "#9AADA0", fontSize: 9 },
  metric: { flexDirection: "row", justifyContent: "space-between", paddingVertical: 9, borderBottomWidth: 0, borderBottomColor: "transparent" },
  metricLabel: { color: "#9AADA0", fontSize: 10, textTransform: "capitalize" },
  metricValue: { color: "#B4C5B8", fontSize: 10, fontWeight: "700" },
  engineMetrics: { flexDirection: "row", flexWrap: "wrap", gap: 9, marginVertical: 12 },
  engineLabel: { color: "#9AADA0", fontSize: 8, textTransform: "uppercase", letterSpacing: .5 },
  engineValue: { color: "#EDF5EF", fontSize: 12, fontWeight: "700", marginTop: 4 },
  attentionHint: { color: "#9AADA0", fontSize: 8, marginTop: 5 },
  attentionPanel: { marginTop: 14, padding: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 11, backgroundColor: "#14231B" },
  livePanel: { marginTop: 12, padding: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 11, backgroundColor: "#14231B" },
  liveHeading: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", marginBottom: 9 },
  liveGrid: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  liveMetric: { width: "47%", gap: 4 },
  featureSpacePanel: { marginTop: 14, padding: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 11, backgroundColor: "#14231B" },
  strategyPanel: { marginTop: 14, padding: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 11, backgroundColor: "#14231B" },
  contributionPanel: { marginTop: 14, padding: 10, borderWidth: 0, borderColor: "transparent", borderRadius: 11, backgroundColor: "#14231B" },
  contributionRow: { paddingVertical: 8, borderTopWidth: 0, borderTopColor: "transparent" },
  strategyGates: { flexDirection: "row", flexWrap: "wrap", gap: 10, marginVertical: 10 },
  strategyWeightRow: { paddingVertical: 8, borderTopWidth: 0, borderTopColor: "transparent" },
  strategyWeightValues: { flexDirection: "row", justifyContent: "space-between", flexWrap: "wrap", gap: 6, marginTop: 5 },
  rawTape: { marginTop: 14, borderWidth: 0, borderColor: "transparent", borderRadius: 11, overflow: "hidden" },
  rawTapeToggle: { padding: 11, flexDirection: "row", justifyContent: "space-between", alignItems: "center", backgroundColor: "#14231B" },
  rawEvent: { padding: 9, borderTopWidth: 0, borderTopColor: "transparent" },
  featureValues: { flexDirection: "row", flexWrap: "wrap", justifyContent: "space-between", gap: 7 },
  featureValue: { width: "30%", flexDirection: "row", justifyContent: "space-between" },
  attentionHeader: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8, marginBottom: 9 },
  attentionTitle: { color: "#B4C5B8", fontSize: 10, fontWeight: "700" },
  attentionCaption: { color: "#9AADA0", fontSize: 8 },
  attentionRow: { flexDirection: "row", alignItems: "center", gap: 3, marginBottom: 3 },
  attentionRowLabel: { width: 36, color: "#9AADA0", fontSize: 8, fontWeight: "700" },
  attentionAxis: { flex: 1, color: "#9AADA0", fontSize: 7, fontWeight: "700", textAlign: "center" },
  attentionCell: { flex: 1, minWidth: 0, height: 25, borderRadius: 4, alignItems: "center", justifyContent: "center" },
  attentionValue: { fontSize: 8, fontVariant: ["tabular-nums"] },
  disclaimer: { color: "#9AADA0", fontSize: 9, lineHeight: 14, padding: 11, backgroundColor: "#101B14", borderRadius: 9, marginTop: 15 },
  modalActions: { flexDirection: "row", justifyContent: "flex-end", gap: 8, padding: 14, borderTopWidth: 0, borderTopColor: "transparent" },
  closeAction: { paddingVertical: 10, paddingHorizontal: 14, borderRadius: 9, backgroundColor: "#1B3827" },
  closeActionText: { color: "#9AADA0", fontSize: 11, fontWeight: "700" },
  saveAction: { paddingVertical: 10, paddingHorizontal: 14, borderRadius: 9, backgroundColor: "#9DE4B0" },
  saveActionText: { color: "#0E1612", fontSize: 11, fontWeight: "700" },

  cardMetaRow: { flexDirection: "row", flexWrap: "wrap", gap: 5, marginLeft: 48, marginTop: 9, marginBottom: 9 },
  cardMetaChip: { overflow: "hidden", color: "#9AADA0", backgroundColor: "#14231B", borderWidth: 0, borderColor: "transparent", borderRadius: 12, paddingHorizontal: 7, paddingVertical: 4, fontSize: 7, fontWeight: "800", letterSpacing: 0.3 },
  cardMetaLive: { color: "#9DE4B0", borderColor: "transparent", backgroundColor: "#1B3827" },
  cardPager: { flexDirection: "row", minHeight: 90, gap: 10, padding: 10, borderRadius: 13, borderWidth: 0, borderColor: "transparent", backgroundColor: "#14231B" },
  cardPagerPrimary: { flex: 1, justifyContent: "center", gap: 5, minWidth: 0 },
  cardKicker: { color: "#9AADA0", fontSize: 7, fontWeight: "800", letterSpacing: 1 },
  cardPagerValue: { color: "#EDF5EF", fontSize: 18, fontWeight: "800", fontVariant: ["tabular-nums"] },
  cardPagerStatus: { color: "#9DE4B0", fontSize: 7, fontWeight: "900", letterSpacing: 0.8 },
  cardPagerNegative: { color: "#E47A82" },
  cardPagerSecondary: { width: "39%", justifyContent: "center", gap: 4, paddingLeft: 9, borderLeftWidth: 0, borderLeftColor: "transparent" },
  cardMetaLabel: { color: "#9AADA0", fontSize: 7, fontWeight: "800" },
  cardMetaValue: { color: "#B4C5B8", fontSize: 9, fontWeight: "700" },
  cardPagerReason: { flex: 1, justifyContent: "center", gap: 5, minWidth: 0, paddingLeft: 9, borderLeftWidth: 0, borderLeftColor: "transparent" },
  cardReasonText: { color: "#B4C5B8", fontSize: 8, lineHeight: 12 },
  cardPagerFooter: { flexDirection: "row", alignItems: "center", gap: 8, marginLeft: 48, marginTop: 8 },
  cardPagerDots: { flexDirection: "row", alignItems: "center", gap: 5 },
  cardPagerDot: { width: 6, height: 6, borderRadius: 4, backgroundColor: "#315A3D" },
  cardPagerDotActive: { width: 18, backgroundColor: "#9DE4B0" },
  cardSwipeHint: { color: "#687A92", fontSize: 7, fontWeight: "800", letterSpacing: 1 },

  marketVectorSummary: { backgroundColor: "#14231B", borderColor: "#244B33", borderWidth: 1, borderRadius: 14, padding: 12, marginBottom: 12 },
  marketVectorTitle: { color: "#EDF5EF", fontSize: 12, fontWeight: "800", letterSpacing: 0.3 },
  marketVectorValue: { color: "#EDF5EF", fontSize: 13, fontWeight: "700", marginTop: 5 },
  marketVectorMeta: { color: "#9AADA0", fontSize: 11, marginTop: 4 },
});
