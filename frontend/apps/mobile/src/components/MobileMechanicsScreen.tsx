import React, { useEffect, useMemo, useRef, useState } from "react";
import { AccessibilityInfo, Modal, Pressable, ScrollView, StyleSheet, Text, View, useWindowDimensions, type DimensionValue } from "react-native";
import Svg, { Circle, G, Line, Path, Polygon, Rect, Text as SvgText } from "react-native-svg";
import {
  buildMechanicsFrame, createMechanicsMotionState, createMechanicsSelection,
  dismissMechanicsSelection, getMechanicsMotionFrame, markMechanicsStale,
  resumeMechanicsMotion, selectMechanicsDecision, selectMechanicsVector,
  updateMechanicsMotion, mechanicsMotionIsActive, type MechanicsFrame, type MechanicsSelection, type MechanicsVector,
} from "@qoin/core";
import type { QoinVectorDecision, QoinMarketState, QoinReplayFrame } from "@qoin/core";
import { getQoinHistoricalCandles, type Candle } from "@qoin/core";
import { CandleChart } from "./CandleChart";
import { OrderTicket } from "./OrderTicket";

type Tab = "Archive" | "Forex" | "Stocks" | "Derivatives";
type Props = { decision: QoinVectorDecision | null; marketState?: QoinMarketState | null; streamStatus: string; mode: Tab; demo?: boolean; symbol: string; onNavigateTab: (tab: Tab) => void; historicalReplay?: boolean; replayFrames?: QoinReplayFrame[]; onBack?: () => void; onSwitchMode?: (mode: "live" | "backtest") => void };
const fmt = (value: number | null | undefined, digits = 5) => value == null || !Number.isFinite(value) ? "—" : value.toFixed(digits);
const clock = () => typeof performance !== "undefined" ? performance.now() : Date.now();

function arrowHead(from: {x:number;y:number}, to: {x:number;y:number}, size: number): string {
  const angle=Math.atan2(to.y-from.y,to.x-from.x),baseX=to.x-Math.cos(angle)*size,baseY=to.y-Math.sin(angle)*size;
  return [to.x+","+to.y,(baseX+Math.cos(angle+Math.PI/2)*size*.55)+","+(baseY+Math.sin(angle+Math.PI/2)*size*.55),(baseX+Math.cos(angle-Math.PI/2)*size*.55)+","+(baseY+Math.sin(angle-Math.PI/2)*size*.55)].join(" ");
}
function VectorCanvas({frame,selectedId,onSelect,height,replayPositions}:{frame:MechanicsFrame;selectedId:string|null;onSelect:(name:string)=>void;height:number;replayPositions?:QoinReplayFrame["mechanics_3d"]}){
  const labelSize=Math.max(8,Math.min(12,14-frame.vectors.length*.15));
  const project=(point:{x:number;y:number;z:number})=>({x:Math.max(54,Math.min(946,500+(point.x+point.z*.32)*142)),y:Math.max(58,Math.min(642,350+(point.y-point.z*.22)*142))});
  const pointFor=(index:number,v:MechanicsVector)=>{
    const spatial=replayPositions?.find(point=>point.id===index+1);
    return spatial?project(spatial):{x:v.origin.x*1000,y:v.origin.y*700};
  };
  return <View style={{height,position:"relative",backgroundColor:"transparent",overflow:"hidden"}}>
    <Svg width="100%" height={height} viewBox="0 0 1000 700" opacity={0.94}>
      {frame.vectors.map((v,index)=>{const p=pointFor(index,v);return <Line key={"force-in-"+v.name} x1={p.x} y1={p.y} x2={500} y2={350} stroke="#F0B90B" strokeOpacity={selectedId==null?.72:(selectedId===v.name?1:.2)} strokeWidth={2}/>;})}
      <Line x1={500} y1={350} x2={365} y2={105} stroke="#F0B90B" strokeWidth={3}/>
      <Line x1={500} y1={350} x2={635} y2={105} stroke="#F0B90B" strokeWidth={3}/>
      <Circle cx={500} cy={350} r={15} fill="#F0B90B"/><SvgText x={500} y={379} fill="#F0B90B" fontSize="15" fontWeight="800" textAnchor="middle">force</SvgText>
      <Circle cx={365} cy={105} r={11} fill="#F0B90B"/><Polygon points="365,98 359,109 371,109" fill="#0B0E11"/><SvgText x={365} y={72} fill="#F0B90B" fontSize="19" fontWeight="900" textAnchor="middle">BUY</SvgText>
      <Circle cx={635} cy={105} r={11} fill="#F0B90B"/><Polygon points="635,112 629,101 641,101" fill="#0B0E11"/><SvgText x={635} y={72} fill="#F0B90B" fontSize="19" fontWeight="900" textAnchor="middle">SELL</SvgText>
      {frame.vectors.map((v,index)=>{const active=selectedId===v.name,muted=selectedId!=null&&!active,o=pointFor(index,v),e={x:o.x+(v.end.x-v.origin.x)*900,y:o.y+(v.end.y-v.origin.y)*630},spatial=replayPositions?.find(point=>point.id===index+1),depth=spatial?Math.max(0,Math.min(1,(spatial.z+2)/4)):0;
        return <G key={v.name} opacity={muted ? .22 : 1}>
          <Circle cx={o.x} cy={o.y} r={(active?8:5)+depth*2} fill="rgba(240,185,11,0.12)"/>
          {v.direction!=null&&v.magnitude!=null?<><Line x1={o.x} y1={o.y} x2={e.x} y2={e.y} stroke={active?"#F0B90B":"#F0B90B"} strokeWidth={v.weight==null?1.4:1.1+Math.min(1,Math.abs(v.weight))*4}/><Polygon points={arrowHead(o,e,11)} fill="#F0B90B"/></>:null}
          <SvgText x={o.x} y={o.y+24} fill={active?"#F0B90B":"#848E9C"} fontSize={active?labelSize+2:labelSize} fontWeight={active?"700":"500"} textAnchor="middle">{v.name.replaceAll("_"," ")}</SvgText>
        </G>;
      })}
    </Svg>
    {frame.vectors.map((v,index)=>{const point=pointFor(index,v);return <Pressable key={v.name} accessibilityRole="button" accessibilityLabel={"Inspect "+v.name.replaceAll("_"," ")} onPress={()=>onSelect(v.name)}
      style={{position:"absolute",left:((point.x/10)+"%") as DimensionValue,top:((point.y/7)+"%") as DimensionValue,width:34,height:34,marginLeft:-17,marginTop:-17,borderRadius:17,backgroundColor:"transparent"}}/>;})}
  </View>;
}
function DetailSheet({decision,vector,frame,onDismiss}:{decision:QoinVectorDecision|null;vector:MechanicsVector|null;frame:MechanicsFrame;onDismiss:()=>void}){
  const touch=useRef<number|null>(null),trace=decision?.feature_trace?.find(x=>x.name===vector?.name);
  const interactions=vector?frame.wires.filter(w=>w.from===vector.name||w.to===vector.name).sort((a,b)=>Math.abs(b.weight)-Math.abs(a.weight)):[];
  const strategy=decision?.strategy_parameters as {bullish_weights?:Record<string,number>;bearish_weights?:Record<string,number>;feature_scales?:Record<string,number>}|undefined;
  const gates=decision?.diagnostics?Object.entries(decision.diagnostics).filter(([,v])=>typeof v==="boolean"):[];
  const limits=decision?.diagnostics?Object.entries(decision.diagnostics).filter(([k,v])=>typeof v==="number"&&/threshold|limit/i.test(k)):[];
  const composition=decision?.adaptive_v2?.composition;
  return <View style={StyleSheet.absoluteFill} pointerEvents="box-none">
    <Pressable style={[StyleSheet.absoluteFill,{backgroundColor:"rgba(100,116,139,0.16)"}]} onPress={onDismiss}/>
    <View style={styles.sheet} onTouchStart={e=>{touch.current=e.nativeEvent.pageY;}} onTouchEnd={e=>{if(touch.current!=null&&e.nativeEvent.pageY-touch.current>70)onDismiss();touch.current=null;}}>
      <View style={styles.handle}/>
      <ScrollView showsVerticalScrollIndicator contentContainerStyle={{paddingBottom:22}}>
        {vector?<><Text style={styles.sheetTitle}>{vector.name.replaceAll("_"," ")}</Text><View style={styles.detailGrid}>
          {[["Raw value",fmt(vector.rawValue)],["Normalized",fmt(vector.normalizedValue)],["Scale",fmt(vector.scale)],["Clamped",fmt(vector.clampedValue)],["Direction",fmt(vector.direction,4)+" rad"],["Magnitude",fmt(vector.magnitude)],["Weight",fmt(vector.weight)],["Spacing",fmt(vector.spacing)]].map(([label,value])=><View key={label} style={styles.detailCell}><Text style={styles.detailLabel}>{label}</Text><Text style={styles.detailValue}>{value}</Text></View>)}
        </View><Text style={styles.sectionTitle}>Interactions</Text>{interactions.length?interactions.map(w=><View style={styles.detailRow} key={w.from+":"+w.to}><Text style={styles.detailLabel}>{w.from} → {w.to}</Text><Text style={styles.detailValue}>{fmt(w.weight)}</Text></View>):<Text style={styles.detailLabel}>No reported interactions for this variable.</Text>}{trace?<Text style={styles.detailLabel}>{trace.transform}</Text>:null}</>
        :<><Text style={styles.sheetTitle}>Decision</Text><View style={styles.detailGrid}>{[["State",decision?.decision??decision?.action?.toUpperCase()??"—"],["Signed score",fmt(decision?.score)],["Alignment",fmt(decision?.alignment)],["Angle",fmt(decision?.angle_radians)+" rad"],["Magnitude",fmt(decision?.magnitude)]].map(([label,value])=><View key={label} style={styles.detailCell}><Text style={styles.detailLabel}>{label}</Text><Text style={styles.detailValue}>{value}</Text></View>)}</View>
          <Text style={styles.sectionTitle}>Contributions</Text>{(decision?.feature_trace??[]).map(x=><View style={styles.detailRow} key={x.name}><Text style={styles.detailLabel}>{x.name.replaceAll("_"," ")}</Text><Text style={styles.detailValue}>B {fmt(x.bullish_weighted_term,4)} · S {fmt(x.bearish_weighted_term,4)}</Text></View>)}
          <Text style={styles.sectionTitle}>Strategy weights</Text>{(decision?.feature_trace??[]).map(x=>{const b=strategy?.bullish_weights?.[x.name],s=strategy?.bearish_weights?.[x.name],scale=strategy?.feature_scales?.[x.name];return b==null&&s==null&&scale==null?null:<View style={styles.detailRow} key={x.name}><Text style={styles.detailLabel}>{x.name.replaceAll("_"," ")}</Text><Text style={styles.detailValue}>{b==null?"—":fmt(b,4)} / {s==null?"—":fmt(s,4)} / {scale==null?"—":fmt(scale,4)}</Text></View>;})}
          <Text style={styles.sectionTitle}>Gate diagnostics</Text>{gates.map(([k,v])=><View style={styles.detailRow} key={k}><Text style={styles.detailLabel}>{k.replaceAll("_"," ")}</Text><Text style={styles.detailValue}>{v?"Yes":"No"}</Text></View>)}{limits.map(([k,v])=><View style={styles.detailRow} key={k}><Text style={styles.detailLabel}>{k.replaceAll("_"," ")}</Text><Text style={styles.detailValue}>{fmt(v as number)}</Text></View>)}
          {composition&&Object.values(composition).some(v=>v!=null)?<><Text style={styles.sectionTitle}>Live / learned composition</Text>{Object.entries(composition).filter(([,v])=>v!=null).map(([k,v])=><View style={styles.detailRow} key={k}><Text style={styles.detailLabel}>{k.replaceAll("_"," ")}</Text><Text style={styles.detailValue}>{typeof v==="boolean"?String(v):typeof v==="number"?fmt(v):String(v)}</Text></View>)}</>:null}
        </>}
      </ScrollView>
    </View>
  </View>;
}
export default function MobileMechanicsScreen({decision,marketState,streamStatus,mode,demo=false,symbol,onNavigateTab,historicalReplay=false,replayFrames=[],onBack,onSwitchMode}:Props){
  const {height,width}=useWindowDimensions(),motion=useRef(createMechanicsMotionState()),raf=useRef<number|null>(null);
  const [chartOpen,setChartOpen]=useState(false),[chartCandles,setChartCandles]=useState<Candle[]>([]),[chartLoading,setChartLoading]=useState(false),[chartError,setChartError]=useState("");
  const [replayIndex,setReplayIndex]=useState(Math.max(0,replayFrames.length-1));
  const replayFrame=historicalReplay&&replayFrames.length?replayFrames[Math.min(replayIndex,replayFrames.length-1)]:null;
  const visibleDecision=useMemo(()=>{
    if(!replayFrame)return decision;
    const source=replayFrame.decision;
    return {symbol,...(source.engine_mechanics??{}),action:source.action,decision:source.action as QoinVectorDecision["decision"],score:source.score??undefined,alignment:source.alignment??undefined,angle_radians:source.angle_radians??undefined,feature_trace:source.feature_trace??[]} as QoinVectorDecision;
  },[decision,replayFrame,symbol]);
  const [selection,setSelection]=useState<MechanicsSelection>(createMechanicsSelection),[frameTick,setFrameTick]=useState(0),[reducedMotion,setReducedMotion]=useState(false);
  useEffect(()=>{
    if(!chartOpen)return;
    let active=true;
    setChartLoading(true);setChartError("");setChartCandles([]);
    getQoinHistoricalCandles(symbol,undefined,"5m",undefined,undefined,50000)
      .then(history=>{if(active)setChartCandles(history.items.map(item=>({time:Math.floor(item.time_ms/1000),open:item.open,high:item.high,low:item.low,close:item.close,volume:item.volume})));})
      .catch(reason=>{if(active)setChartError(reason instanceof Error?reason.message:"Historical chart data unavailable");})
      .finally(()=>{if(active)setChartLoading(false);});
    return()=>{active=false;};
  },[chartOpen,symbol]);

  const frame=useMemo(()=>buildMechanicsFrame(visibleDecision),[visibleDecision]),stale=!historicalReplay&&streamStatus!=="connected";
  const displayFrame=useMemo(()=>getMechanicsMotionFrame(motion.current,clock()),[frameTick,frame]);
  const selected=selection.selectedId?frame.vectors.find(v=>v.name===selection.selectedId)??null:null;
  useEffect(()=>{let active=true;AccessibilityInfo.isReduceMotionEnabled().then(v=>{if(active)setReducedMotion(v);}).catch(()=>undefined);const sub=AccessibilityInfo.addEventListener("reduceMotionChanged",setReducedMotion);return()=>{active=false;sub.remove();};},[]);
  useEffect(()=>{if(raf.current!=null)cancelAnimationFrame(raf.current);const now=clock();
    if(stale){const seeded=motion.current.to?motion.current:updateMechanicsMotion(motion.current,frame,now,0);motion.current=markMechanicsStale(seeded,now);setFrameTick(v=>v+1);return;}
    motion.current=resumeMechanicsMotion(motion.current);motion.current=updateMechanicsMotion(motion.current,frame,now,reducedMotion?0:undefined);
    const draw=(timestamp:number)=>{setFrameTick(v=>v+1);if(mechanicsMotionIsActive(motion.current,timestamp))raf.current=requestAnimationFrame(draw);else raf.current=null;};
    setFrameTick(v=>v+1);if(motion.current.duration>0)raf.current=requestAnimationFrame(draw);
    return()=>{if(raf.current!=null)cancelAnimationFrame(raf.current);};
  },[frame,stale,reducedMotion]);
  const score=visibleDecision?.score,threshold=visibleDecision?.diagnostics?.signal_threshold??visibleDecision?.diagnostics?.threshold;
  const distance=score==null||threshold==null?null:threshold-Math.abs(score),tight=distance==null||threshold==null||threshold<=0?0:1-Math.min(1,Math.abs(distance)/threshold);
  const nav=(tab:Tab)=>{setSelection(dismissMechanicsSelection());onNavigateTab(tab);};
  return <View style={styles.screen}>
    {historicalReplay?<View style={{position:"absolute",top:8,left:12,right:12,zIndex:5,flexDirection:"row",alignItems:"center",justifyContent:"space-between",padding:9,borderRadius:12,backgroundColor: "#0B0E11"}}><Pressable onPress={onBack} accessibilityRole="button"><Text style={{color: "#F0B90B",fontWeight:"800",fontSize:11}}>‹ Back to replay</Text></Pressable><Text style={{color: "#848E9C",fontSize:9}}>{replayFrame?new Date(replayFrame.event_ts_ms).toLocaleString():"No replay frame"}</Text><View style={{flexDirection:"row",alignItems:"center",gap:8}}><Pressable accessibilityRole="button" accessibilityLabel="Open price chart" onPress={()=>setChartOpen(true)} style={styles.chartTrigger}><Svg width={19} height={19} viewBox="0 0 24 24" fill="none" stroke="#848E9C" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round"><Path d="M3 19.5h18M5 16l4-4 3 2 7-7M15 7h4v4"/></Svg></Pressable><Pressable disabled={replayIndex<=0} onPress={()=>setReplayIndex(i=>Math.max(0,i-1))}><Text style={{color:replayIndex<=0?"#B7C0CC":"#F0B90B",fontWeight:"800"}}>‹</Text></Pressable><Text style={{color: "#848E9C",fontSize:9}}>{replayFrames.length?`${replayIndex+1}/${replayFrames.length}`:"0/0"}</Text><Pressable disabled={replayIndex>=replayFrames.length-1} onPress={()=>setReplayIndex(i=>Math.min(replayFrames.length-1,i+1))}><Text style={{color:replayIndex>=replayFrames.length-1?"#B7C0CC":"#F0B90B",fontWeight:"800"}}>›</Text></Pressable></View></View>:null}
    {!historicalReplay?<View style={{position:"absolute",top:8,left:12,right:12,zIndex:5,flexDirection:"row",alignItems:"center",justifyContent:"space-between",padding:8,borderRadius:12,backgroundColor: "#0B0E11"}}><View><Text style={{color: "#848E9C",fontSize:8,fontWeight:"900",letterSpacing:1}}>LIVE MARKET ENGINE</Text><Text style={{color: "#EAECEF",fontSize:9,fontWeight:"700"}}>{streamStatus==="connected"?"STREAM CONNECTED":streamStatus.toUpperCase()}</Text></View><View style={{flexDirection:"row",alignItems:"center",gap:7}}><Pressable accessibilityRole="button" accessibilityLabel="Open price chart" onPress={()=>setChartOpen(true)} style={styles.chartTrigger}><Svg width={19} height={19} viewBox="0 0 24 24" fill="none" stroke="#848E9C" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round"><Path d="M3 19.5h18M5 16l4-4 3 2 7-7M15 7h4v4"/></Svg></Pressable><View style={{flexDirection:"row",gap:4,padding:3,borderRadius:20,backgroundColor: "rgba(240,185,11,0.12)"}}><View style={{paddingVertical:7,paddingHorizontal:11,borderRadius:16,backgroundColor: "#F0B90B"}}><Text style={{color:"#0B0E11",fontSize:9,fontWeight:"900"}}>Live</Text></View><Pressable accessibilityRole="button" onPress={()=>onSwitchMode?.("backtest")} style={{paddingVertical:7,paddingHorizontal:11,borderRadius:16}}><Text style={{color: "#F0B90B",fontSize:9,fontWeight:"900"}}>Backtest</Text></Pressable></View></View></View>:null}
    <View style={{flex:1,justifyContent:"center",paddingHorizontal:10,paddingTop:historicalReplay?52:52,paddingBottom:76}}>
      <VectorCanvas frame={displayFrame} selectedId={selection.selectedId} onSelect={name=>setSelection(s=>selectMechanicsVector(s,name))} height={Math.max(260,Math.min(height-245,width*0.72))} replayPositions={replayFrame?.mechanics_3d}/>
    </View>
    <ScrollView horizontal showsHorizontalScrollIndicator={false} style={{position:"absolute",left:10,right:10,bottom:142,maxHeight:56}} contentContainerStyle={{gap:7,alignItems:"center"}}>
      {[
        ["Source",marketState?.venue??(historicalReplay?"Persisted replay":"—")],
        ["Last price",fmt(replayFrame?.state.last_price??marketState?.last_price,6)],
        ["Bid",fmt(marketState?.best_bid,6)],["Ask",fmt(marketState?.best_ask,6)],
        ["Spread",fmt(replayFrame?.state.spread_bps??marketState?.spread_bps,2)+" bps"],
        ["Order flow",fmt(replayFrame?.state.ofi??marketState?.order_flow_imbalance,4)],
        ["Liquidity",fmt(replayFrame?.state.liquidity_imbalance??marketState?.liquidity_imbalance,4)],
        ["Volatility",fmt(replayFrame?.state.ewma_abs_return,6)],
        ["Funding",fmt(replayFrame?.state.funding_rate??marketState?.funding_rate,6)],
        ["Open interest Δ",fmt(replayFrame?.state.open_interest_change,4)],
        ["Liquidations",fmt(replayFrame?.state.liquidation_pressure,4)],
        ["Basis",fmt(replayFrame?.state.basis_bps,4)],
        ["Events",String(replayFrame?.state.event_count??marketState?.trade_count??"—")],
      ].map(([label,value])=><View key={label} style={{paddingHorizontal:10,paddingVertical:7,borderRadius:9,borderWidth:1,borderColor: "#2B3139",backgroundColor: "#0B0E11"}}>
        <Text style={{color: "#848E9C",fontSize:8}}>{label}</Text><Text style={{color: "#EAECEF",fontSize:9,fontWeight:"700"}}>{value}</Text>
      </View>)}
    </ScrollView>
    <Pressable accessibilityRole="button" accessibilityLabel="Inspect decision" onPress={()=>setSelection(selectMechanicsDecision())}
      style={[styles.decisionStrip,{gap:Math.max(5,12-tight*6),padding:Math.max(8,12-tight*4)}]}>
      <Text style={styles.decisionState}>{visibleDecision?.decision??visibleDecision?.action?.toUpperCase()??"—"}</Text>
      <Text style={styles.stripText}>Score <Text style={styles.stripValue}>{fmt(score)}</Text></Text>
      <Text style={styles.stripText}>Threshold <Text style={styles.stripValue}>{fmt(distance)}</Text></Text>
      <Text style={styles.stripText}>Alignment <Text style={styles.stripValue}>{fmt(visibleDecision?.alignment)}</Text></Text>
      <Text style={styles.stripText}>Angle <Text style={styles.stripValue}>{fmt(visibleDecision?.angle_radians)}</Text></Text>
      <Text style={styles.stripText}>Magnitude <Text style={styles.stripValue}>{fmt(visibleDecision?.magnitude)}</Text></Text>
      {stale?<Text style={styles.stale}>STALE</Text>:null}
    </Pressable>
    {historicalReplay || demo ? <Text style={styles.detailLabel}>{demo ? "Demo instrument · sample archive data only. Broker execution is disabled." : "Historical replay · broker execution is disabled."}</Text> : <OrderTicket symbol={symbol} />}
    {selection.modalOpen?<DetailSheet decision={visibleDecision} vector={selected} frame={frame} onDismiss={()=>setSelection(dismissMechanicsSelection())}/>:null}
    <Modal visible={chartOpen} transparent animationType="slide" statusBarTranslucent onRequestClose={()=>setChartOpen(false)}>
      <View style={styles.chartBackdrop}>
        <Pressable style={StyleSheet.absoluteFill} onPress={()=>setChartOpen(false)} accessibilityRole="button" accessibilityLabel="Close chart"/>
        <View style={styles.chartSheet}>
          <View style={styles.chartHeader}>
            <View><Text style={styles.chartEyebrow}>MARKET CHART · 5 MINUTE BARS</Text><Text style={styles.chartTitle}>{symbol}</Text></View>
            <Pressable onPress={()=>setChartOpen(false)} accessibilityRole="button" accessibilityLabel="Close chart" style={styles.chartClose}><Text style={styles.chartCloseText}>×</Text></Pressable>
          </View>
          <ScrollView contentContainerStyle={{paddingHorizontal:14,paddingBottom:Math.max(20,30)}} showsVerticalScrollIndicator={false}>
            {chartLoading?<Text style={styles.chartMessage}>Loading market history…</Text>:chartError?<Text style={styles.chartMessage}>{chartError}</Text>:chartCandles.length===0?<Text style={styles.chartMessage}>No stored market candles are available for this instrument yet.</Text>:<CandleChart candles={chartCandles} width={Math.max(280,width-28)} height={300}/>}
            <Text style={styles.chartFootnote}>Historical market events · source data only</Text>
          </ScrollView>
        </View>
      </View>
    </Modal>
    <View style={styles.nav}>
      {(["Archive","Forex","Stocks","Derivatives"] as Tab[]).map(tab=><Pressable key={tab} onPress={()=>nav(tab)} style={[styles.navItem,mode===tab&&styles.navActive]} accessibilityRole="button" accessibilityLabel={tab}>
        <Svg width={19} height={19} viewBox="0 0 24 24" fill="none" stroke={mode===tab?"#F0B90B":"#848E9C"} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round">
          {tab==="Archive"?<><Rect x={3.5} y={4} width={17} height={4} rx={1.3}/><Path d="M5 8.5v10.2A1.8 1.8 0 0 0 6.8 20.5h10.4A1.8 1.8 0 0 0 19 18.7V8.5M9 12h6"/></>:tab==="Forex"?<><Circle cx={12} cy={12} r={8.5}/><Path d="M4 12h16M12 3.5c2.2 2.3 3.2 5.1 3.2 8.5s-1 6.2-3.2 8.5c-2.2-2.3-3.2-5.1-3.2-8.5S9.8 5.8 12 3.5Z"/></>:tab==="Stocks"?<Path d="M4 19.5V13M10 19.5V8M16 19.5V4.5M22 19.5H2"/>:<Path d="M4 18.5 9 13l3 2.5 7-8M14 7.5h5v5M4 21h16"/>}
        </Svg>
      </Pressable>)}
    </View>
  </View>;
}
const styles=StyleSheet.create({
  screen:{flex:1,backgroundColor: "#0B0E11",paddingTop:0},
  decisionStrip:{position:"absolute",left:10,right:10,bottom:76,minHeight:54,flexDirection:"row",alignItems:"center",justifyContent:"space-between",flexWrap:"wrap",borderWidth:1,borderColor: "#2B3139",borderRadius:14,backgroundColor: "#0B0E11"},
  decisionState:{color: "#F0B90B",fontSize:10,fontWeight:"800"},stripText:{color: "#848E9C",fontSize:8},stripValue:{color: "#EAECEF",fontSize:8,fontWeight:"700"},stale:{color:"#F6465D",fontSize:7,fontWeight:"800"},
  sheet:{position:"absolute",left:0,right:0,bottom:0,maxHeight:"72%",paddingHorizontal:16,paddingTop:10,paddingBottom:Math.max(24,30),borderTopWidth:1,borderColor: "#2B3139",borderTopLeftRadius:21,borderTopRightRadius:21,backgroundColor: "#0B0E11"},
  handle:{width:42,height:4,alignSelf:"center",marginBottom:15,borderRadius:4,backgroundColor: "#2B3139"},
  sheetTitle:{color: "#EAECEF",fontSize:17,fontWeight:"800",marginBottom:14,textTransform:"capitalize"},detailGrid:{flexDirection:"row",flexWrap:"wrap",gap:10},detailCell:{width:"47%",gap:4},detailLabel:{color: "#848E9C",fontSize:9},detailValue:{color: "#EAECEF",fontSize:10,fontWeight:"700",fontVariant:["tabular-nums"]},sectionTitle:{color: "#F0B90B",fontSize:10,fontWeight:"800",marginTop:17,marginBottom:7},detailRow:{flexDirection:"row",justifyContent:"space-between",gap:12,paddingVertical:8,borderBottomWidth:1,borderBottomColor:"#2B3139"},
  chartTrigger:{width:34,height:34,alignItems:"center",justifyContent:"center",borderRadius:17},
  chartBackdrop:{flex:1,justifyContent:"flex-end",backgroundColor:"rgba(0,0,0,0.38)"},
  chartSheet:{maxHeight:"82%",borderTopLeftRadius:22,borderTopRightRadius:22,overflow:"hidden",paddingTop:13,paddingBottom:0,backgroundColor:"#FFFFFF"},
  chartHeader:{flexDirection:"row",alignItems:"center",justifyContent:"space-between",paddingHorizontal:16,paddingBottom:12},
  chartEyebrow:{color:"#7B8494",fontSize:8,fontWeight:"900",letterSpacing:1.2},chartTitle:{color:"#1D4ED8",fontSize:15,fontWeight:"800",marginTop:3},
  chartClose:{width:32,height:32,borderRadius:16,backgroundColor:"#F4F6FA",alignItems:"center",justifyContent:"center"},chartCloseText:{color:"#1D4ED8",fontSize:23,lineHeight:26},
  chartMessage:{minHeight:180,textAlign:"center",textAlignVertical:"center",color:"#7B8494",fontSize:11},chartFootnote:{marginTop:10,color:"#7B8494",fontSize:9},
  nav:{position:"absolute",bottom:14,alignSelf:"center",flexDirection:"row",alignItems:"center",gap:5,padding:5,borderRadius:999,borderWidth:1,borderColor: "#2B3139",backgroundColor: "#0B0E11",elevation:9},
  navItem:{width:43,height:43,alignItems:"center",justifyContent:"center",borderRadius:999},navActive:{backgroundColor: "#181A20"},navText:{color: "#848E9C",fontSize:17},navTextActive:{color: "#F0B90B"},
});
