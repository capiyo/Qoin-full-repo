import React, { useEffect, useMemo, useRef, useState } from "react";
import { AccessibilityInfo, Image, PanResponder, Pressable, ScrollView, StyleSheet, View, useWindowDimensions, type DimensionValue } from "react-native";
import { Text } from "./Typography";
import Svg, { Circle, Defs, Ellipse, G, Line, Path, RadialGradient, Stop, Text as SvgText } from "react-native-svg";
import {
  buildMechanicsFrame, createMechanicsMotionState, createMechanicsSelection,
  dismissMechanicsSelection, getMechanicsMotionFrame, markMechanicsStale,
  resumeMechanicsMotion, selectMechanicsVector,
  updateMechanicsMotion, mechanicsMotionIsActive, type MechanicsFrame, type MechanicsSelection, type MechanicsVector,
} from "@qoin/core";
import type { QoinVectorDecision, QoinMarketState, QoinReplayFrame } from "@qoin/core";
import { getQoinHistoricalCandles, getQoinDecisionExecutionAttempts, getQoinAdaptiveTemporalHistory, formatDecisionExecutionOutcome, formatReplayExecutionOutcome, type QoinDecisionExecutionAttempt, type QoinTemporalCalibration, type QoinHistoricalCandles, type Candle } from "@qoin/core";
import { CandleChart } from "./CandleChart";
import { TradingViewChart } from "./TradingViewChart";

type Tab = "Archive" | "Forex" | "Stocks" | "Derivatives";
type Props = { decision: QoinVectorDecision | null; marketState?: QoinMarketState | null; streamStatus: string; chartMarket?: string; marketProfile?: "forex" | "stocks" | "derivatives"; mode: Tab; demo?: boolean; symbol: string; onNavigateTab: (tab: Tab) => void; historicalReplay?: boolean; replayFrames?: QoinReplayFrame[]; onBack?: () => void; title?: string; provider?: string; venue?: string; initialChartOpen?: boolean; onSwitchMode?: (mode: "live" | "backtest") => void };
function mechanicsProviderLogoUrl(provider?: string, venue?: string): string | undefined {
  const identity = [provider, venue].filter(Boolean).join(" ").toLowerCase();
  const domains: Array<[RegExp, string]> = [
    [/binance/, "binance.com"], [/exness/, "exness.com"], [/alpaca/, "alpaca.markets"],
    [/oanda/, "oanda.com"], [/ctrader|spotware/, "ctrader.com"], [/\big\b|ig markets/, "ig.com"],
    [/kraken/, "kraken.com"], [/coinbase/, "coinbase.com"], [/bybit/, "bybit.com"],
    [/okx/, "okx.com"], [/bitget/, "bitget.com"], [/interactive brokers|\bibkr\b/, "interactivebrokers.com"],
    [/tradier/, "tradier.com"], [/capital\.com|capitalcom/, "capital.com"], [/pepperstone/, "pepperstone.com"],
    [/\bxm\b/, "xm.com"], [/forex\.com/, "forex.com"], [/\bderiv\b/, "deriv.com"],
    [/tastytrade/, "tastytrade.com"],
  ];
  const match = domains.find(([pattern]) => pattern.test(identity));
  return match ? "https://www.google.com/s2/favicons?domain=" + match[1] + "&sz=128" : undefined;
}
const fmt = (value: number | null | undefined, digits = 5) => value == null || !Number.isFinite(value) ? "—" : value.toFixed(digits);
const clock = () => typeof performance !== "undefined" ? performance.now() : Date.now();

function arrowHead(from: {x:number;y:number}, to: {x:number;y:number}, size: number): string {
  const angle=Math.atan2(to.y-from.y,to.x-from.x),baseX=to.x-Math.cos(angle)*size,baseY=to.y-Math.sin(angle)*size;
  return [to.x+","+to.y,(baseX+Math.cos(angle+Math.PI/2)*size*.55)+","+(baseY+Math.sin(angle+Math.PI/2)*size*.55),(baseX+Math.cos(angle-Math.PI/2)*size*.55)+","+(baseY+Math.sin(angle-Math.PI/2)*size*.55)].join(" ");
}
function VectorCanvas({frame,selectedId,onSelect,height,width,replayPositions,outcome}:{frame:MechanicsFrame;selectedId:string|null;onSelect:(name:string)=>void;height:number;width:number;replayPositions?:QoinReplayFrame["mechanics_3d"];outcome:string}){
  // A native, perspective-projected 3D scene. It uses the same live Mechanics
  // vectors and replay coordinates without requiring WebGL on mobile devices.
  // Match the desktop field's continuous edge-flow clock. The scene geometry
  // is still driven by the current engine frame; this clock only animates flow
  // travelling over the measured relationships.
  const [rotation,setRotation]=useState(0);
  useEffect(()=>{
    let raf=0,last=0,active=true;
    const animate=(timestamp:number)=>{
      if(!active)return;
      if(timestamp-last>=33){last=timestamp;setRotation(timestamp*0.00018);}
      raf=requestAnimationFrame(animate);
    };
    raf=requestAnimationFrame(animate);
    return()=>{active=false;cancelAnimationFrame(raf);};
  },[]);
  const glyphScale=Math.max(0.72,Math.min(1.08,Math.min(width/390,height/520)));
  const labelSize=Math.max(7,Math.min(10,10.5-frame.vectors.length*.08))*glyphScale;
  const center={x:500,y:350};
  const radius=Math.min(238,Math.max(150,frame.vectors.length*17));
  const replayById=new Map((replayPositions??[]).map(point=>[point.id,point]));
  const project=(index:number,vector:MechanicsVector)=>{
    const replay=replayById.get(index+1);
    let x:number,y:number,z:number;
    if(replay){x=replay.x;y=replay.y;z=replay.z;}
    else{
      // Engine-published variable positions are authoritative. The core frame
      // supplies deterministic positions only when the engine has no learned
      // layout for this decision.
      const vertical=Math.max(-1,Math.min(1,(0.39-vector.origin.y)/0.26));
      const ring=Math.sqrt(Math.max(0,1-vertical*vertical));
      const theta=((vector.origin.x-0.5)/0.36)*Math.PI*2;
      x=Math.cos(theta)*ring*2.15;
      y=vertical*2.15;
      z=Math.sin(theta)*ring*2.15;
      // Engine measurements move each variable away from its neutral anchor.
      // No synthetic variable values are introduced: absent measurements stay
      // at the neutral anchor until the next real decision frame arrives.
      const normalized=typeof vector.normalizedValue === "number" && Number.isFinite(vector.normalizedValue)?Math.max(-1,Math.min(1,vector.normalizedValue)):0;
      const directionX=vector.end.x-vector.origin.x;
      const directionY=vector.end.y-vector.origin.y;
      const directionLength=Math.hypot(directionX,directionY)||1;
      const influence=Math.max(-1,Math.min(1,normalized));
      x+=(directionX/directionLength)*influence*0.34;
      y+=(directionY/directionLength)*influence*0.34;
      z+=influence*0.22;
    }
    const cos=Math.cos(rotation),sin=Math.sin(rotation);
    const rx=x*cos-z*sin,rz=x*sin+z*cos;
    const tilt=0.24,ry=y*Math.cos(tilt)-rz*Math.sin(tilt),depth=y*Math.sin(tilt)+rz*Math.cos(tilt);
    const camera=7.2,scale=camera/(camera-depth);
    return {x:center.x+rx*radius/2.15*scale,y:center.y-ry*radius/2.15*scale,z:depth,scale};
  };
  const points=frame.vectors.map((v,index)=>project(index,v));
  // Desktop Mechanics always renders a complete graph for the discovered
  // variable set. Missing learned weights remain visibly weak, never fabricated.
  const directedWeights=new Map(frame.wires.filter(wire=>wire.from!==wire.to).map(wire=>[wire.from+"\\u0000"+wire.to,wire.weight]));
  const pairWires:Array<{from:string;to:string;weight:number}>=[];
  for(let from=0;from<frame.vectors.length;from++)for(let to=from+1;to<frame.vectors.length;to++){
    const a=frame.vectors[from].name,b=frame.vectors[to].name;
    const forward=directedWeights.get(a+"\\u0000"+b),reverse=directedWeights.get(b+"\\u0000"+a);
    const weight=forward!=null&&reverse!=null?(forward+reverse)/2:forward??reverse??0;
    pairWires.push({from:a,to:b,weight});
  }
  const vectorIndices=new Map<string,number>(frame.vectors.map((vector,index)=>[vector.name,index] as const));
  const ordered=frame.vectors.map((vector,index)=>({vector,index,point:points[index]})).sort((a,b)=>a.point.z-b.point.z);
  const hitPoint=(point:{x:number;y:number})=>({left:(point.x/10)+"%" as DimensionValue,top:(point.y/7)+"%" as DimensionValue});
  return <View style={{height,position:"relative",backgroundColor:"transparent",overflow:"hidden"}}>
    <Svg width="100%" height={height} viewBox="0 0 1000 700">
      <Circle cx={500} cy={350} r={radius+38} fill="none" stroke="#2B3139" strokeOpacity={0.48} strokeWidth={1}/>
      <G rotation={rotation*18} origin="500,350">
        <Ellipse cx={500} cy={350} rx={radius+18} ry={radius*.39} fill="none" stroke="#848E9C" strokeOpacity={0.17} strokeWidth={1}/>
        <Ellipse cx={500} cy={350} rx={radius*.39} ry={radius+18} fill="none" stroke="#848E9C" strokeOpacity={0.12} strokeWidth={1}/>
      </G>
      {pairWires.map(wire=>{
        const fromIndex=vectorIndices.get(wire.from),toIndex=vectorIndices.get(wire.to);
        if(fromIndex==null||toIndex==null)return null;
        const a=points[fromIndex],b=points[toIndex],active=selectedId==null||selectedId===wire.from||selectedId===wire.to;
        const strength=Math.max(0,Math.min(1,Math.abs(wire.weight)));
        const bend=(fromIndex+toIndex)%2===0?1:-1;
        const cx=(a.x+b.x)/2+(350-a.y-b.y)*0.08*bend;
        const cy=(a.y+b.y)/2+(500-a.x-b.x)*0.08*bend;
        const pointAt=(t:number)=>({x:(1-t)*(1-t)*a.x+2*(1-t)*t*cx+t*t*b.x,y:(1-t)*(1-t)*a.y+2*(1-t)*t*cy+t*t*b.y});
        const phase=(rotation+((fromIndex*frame.vectors.length+toIndex)*0.137))%1;
        const forward=pointAt(phase),forwardEnd=pointAt(Math.min(1,phase+.075));
        const reverse=pointAt(1-phase),reverseEnd=pointAt(Math.max(0,1-phase-.075));
        return <G key={"peer-"+wire.from+"-"+wire.to}>
          <Path d={`M ${a.x} ${a.y} Q ${cx} ${cy} ${b.x} ${b.y}`} fill="none" stroke="#F0B90B" strokeOpacity={active?Math.max(.12,Math.min(.38,.1+strength*.28)):.045} strokeWidth={Math.max(.55,Math.min(1.6,strength*1.4))}/>
          {strength>.02?<G opacity={active?Math.max(.34,Math.min(.88,.3+strength*2.2)):.12}>
            <Line x1={forward.x} y1={forward.y} x2={forwardEnd.x} y2={forwardEnd.y} stroke="#FFD76A" strokeWidth={2.2}/>
            <Line x1={reverse.x} y1={reverse.y} x2={reverseEnd.x} y2={reverseEnd.y} stroke="#FFD76A" strokeWidth={2.2}/>
          </G>:null}
        </G>;
      })}
      {points.map((point,index)=><Line key={"force-"+index} x1={point.x} y1={point.y} x2={500} y2={350} stroke="#F0B90B" strokeOpacity={selectedId==null ? 0.45 : (selectedId===frame.vectors[index].name ? 0.9 : 0.12)} strokeWidth={1.2}/>)}
      <Circle cx={500} cy={350} r={17*glyphScale} fill="#F0B90B"/>
      <SvgText x={500} y={350+30*glyphScale} fill="#F0B90B" fontSize={12*glyphScale} fontWeight="900" textAnchor="middle">{outcome==="BUY"||outcome==="SELL"?outcome:"NEUTRAL"}</SvgText>
      {ordered.map(({vector,index,point})=>{
        const active=selectedId===vector.name,muted=selectedId!=null&&!active;
        const depthOpacity=Math.max(.48,Math.min(1,.72+point.z*.09));
        const r=(active?8:5)*glyphScale*point.scale;
        const end={x:point.x+(vector.end.x-vector.origin.x)*260*point.scale,y:point.y+(vector.end.y-vector.origin.y)*260*point.scale};
        return <G key={vector.name} opacity={muted ? 0.2 : depthOpacity}>
          <Circle cx={point.x} cy={point.y} r={r*2.1} fill="none" stroke="#F0B90B" strokeOpacity={active ? 0.55 : 0.2} strokeWidth={1}/>
          <Circle cx={point.x} cy={point.y} r={r} fill={active?"#F0B90B":"#B7BDC6"}/>
          {vector.direction!=null&&vector.magnitude!=null?<Line x1={point.x} y1={point.y} x2={end.x} y2={end.y} stroke="#F0B90B" strokeWidth={(active?2.2:1.2)*glyphScale}/>:null}
          <SvgText x={point.x} y={point.y+20*glyphScale*point.scale} fill={active?"#F0B90B":"#B7BDC6"} fontSize={active?labelSize+1:labelSize} fontWeight={active?"700":"500"} textAnchor="middle">{vector.name.replaceAll("_"," ")}</SvgText>
        </G>;
      })}
    </Svg>
    {frame.vectors.map((vector,index)=>{
      const point=points[index];
      return <Pressable key={vector.name} accessibilityRole="button" accessibilityLabel={"Inspect "+vector.name.replaceAll("_"," ")} onPress={()=>onSelect(vector.name)}
        style={{position:"absolute",...hitPoint(point),width:38,height:38,marginLeft:-19,marginTop:-19,borderRadius:19,backgroundColor:"transparent"}}/>;
    })}
  </View>;
}
function VariableMeasurements({frame}:{frame:MechanicsFrame}) {
  const measurements=[
    {key:"rawValue",label:"RAW"},
    {key:"normalizedValue",label:"NORMAL"},
    {key:"scale",label:"SCALE"},
    {key:"clampedValue",label:"CLAMPED"},
  ] as const;
  return <View style={styles.measurements}>
    <View style={styles.measurementsHeader}>
      <Text style={styles.measurementsTitle}>Variables & measurements</Text>
      <Text style={styles.measurementsCount}>{frame.vectors.length.toLocaleString()} discovered</Text>
    </View>
    <View style={styles.measurementLabels}>
      <Text style={[styles.measurementColumnLabel,{flex:1.35}]}>VARIABLE</Text>
      {measurements.map(item=><Text key={item.key} style={styles.measurementColumnLabel}>{item.label}</Text>)}
    </View>
    {frame.vectors.map(vector=><View key={vector.name} style={styles.measurementRow}>
      <Text numberOfLines={1} style={[styles.measurementName,{flex:1.35}]}>{vector.name.replaceAll("_"," ")}</Text>
      {measurements.map(item=><Text key={item.key} style={styles.measurementValue}>{fmt(item.key==="normalizedValue"?(vector.hierarchyNormalizedValue??vector.normalizedValue):vector[item.key])}</Text>)}
    </View>)}
  </View>;
}
type HierarchyFeederView = {
  key:string; mainstream_key:string; status:"available"|"missing"|"stale"|"invalid"|"unsupported"|string; normalized_value:number|null;
  directional_value:number|null; interconnected_value?:number|null; interconnected_directional_value?:number|null;
  quality:number; learned_influence:number; source:string;
  event_time_ms?:number; available_at_ms?:number;
};
type HierarchyMainstreamView = { key:string; normalized_value:number|null; directional_value:number|null; base_normalized_value?:number|null; base_directional_value?:number|null; coverage:number; feeder_keys:string[] };
type HierarchyRelationshipView = {
  source_key:string; target_key:string; source_provenance:string; target_provenance:string;
  normalization_fingerprint:string; training:{count:number}; validation_samples:number;
  validation_baseline_sse:number; validation_model_sse:number; signed_influence:number;
  weight:number; confidence:number; status:"candidate"|"active"|"rejected"|string;
};
type HierarchySnapshotView = {
  event_time_ms?:number; feeders:HierarchyFeederView[]; mainstreams?:HierarchyMainstreamView[];
  normalized_market_vector?:Array<number|null>; market_normalized_value?:number|null;
  market_directional_value?:number|null; layer_keys:string[]; all_layer_relationships:number[][];
  feeder_relationship_states?:HierarchyRelationshipView[]; mainstream_relationship_states?:HierarchyRelationshipView[];
};
type AdaptiveReplayDecision = QoinVectorDecision & {
  hierarchy?:{normalized_snapshot?:HierarchySnapshotView}|null;
  feature_names?:string[];
  feature_values?:Array<number|null>;
  attention?:number[][];
  learned_relationships?:number[][];
  attended_features?:number[];
  directional_contributions?:number[];
  variable_positions?:Record<string,{x:number;y:number}>;
  adaptive_v2?:{variable_positions?:Record<string,{x:number;y:number}>};
  action?:string;
};
function isAdaptiveReplayDecision(decision:QoinVectorDecision|null):decision is AdaptiveReplayDecision{
  const trace=decision as AdaptiveReplayDecision|null;
  if(!trace)return false;
  const names=trace.feature_names,attention=trace.attention,learned=trace.learned_relationships;
  // An explicitly empty discovered schema is real engine output. Never replace
  // it with a fixed seven-variable template.
  if(!Array.isArray(names)||!Array.isArray(attention)||!Array.isArray(learned))return false;
  const count=names.length;
  return attention.length===count&&attention.every(row=>row.length===count)&&learned.length===count&&learned.every(row=>row.length===count);
}
function getHierarchySnapshot(decision:QoinVectorDecision|null):HierarchySnapshotView|undefined{
  if(!decision)return undefined;
  const root=(decision as AdaptiveReplayDecision).hierarchy?.normalized_snapshot;
  if(root&&(root.mainstreams?.length||root.feeders?.length))return root;
  const accountSnapshots=Object.values(decision.account_adaptive_decisions??{})
    .map(item=>item.hierarchy?.normalized_snapshot as HierarchySnapshotView|undefined)
    .filter((item):item is HierarchySnapshotView=>!!item&&(item.mainstreams?.length??0)>0)
    .sort((a,b)=>(b.event_time_ms??0)-(a.event_time_ms??0));
  return accountSnapshots[0];
}
function FeederCanvas({feeders,width,hierarchy,mainstreamKey}:{feeders:HierarchyFeederView[];width:number;hierarchy?:HierarchySnapshotView;mainstreamKey:string}){
  // Native renderer mirrors the desktop FieldCanvas camera, sphere geometry,
  // curved complete graph, guide planes, depth sorting and node lighting.
  // Engine measurement is the only live input that deforms the feeder field.
  const [camera,setCamera]=useState({yaw:-0.48,pitch:0.28,zoom:1});
  const drag=useRef<{x:number;y:number;lastX:number;lastY:number;moved:boolean}|null>(null);
  const geometry=useMemo(()=>{
    const radius=2.18, golden=Math.PI*(3-Math.sqrt(5)),distance=7.2*Math.max(1,300/Math.max(1,width)*0.88)/camera.zoom;
    const eye:[number,number,number]=[
      Math.sin(camera.yaw)*Math.cos(camera.pitch)*distance,
      Math.sin(camera.pitch)*distance,
      Math.cos(camera.yaw)*Math.cos(camera.pitch)*distance
    ];
    const backward=[eye[0],eye[1],eye[2]],fl=Math.hypot(...backward)||1;
    const zAxis=backward.map(v=>v/fl);
    const up=[0,1,0],cross=(a:number[],b:number[])=>[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];
    const norm=(v:number[])=>{const n=Math.hypot(...v)||1;return v.map(x=>x/n);};
    const xAxis=norm(cross(up,zAxis)),yAxis=cross(zAxis,xAxis);
    const f=1/Math.tan(Math.PI/4.1/2),aspect=Math.max(.25,width/300);
    const project=(p:number[])=>{
      const dx=p[0]-eye[0],dy=p[1]-eye[1],dz=p[2]-eye[2];
      const vx=xAxis[0]*dx+xAxis[1]*dy+xAxis[2]*dz;
      const vy=yAxis[0]*dx+yAxis[1]*dy+yAxis[2]*dz;
      const vz=zAxis[0]*dx+zAxis[1]*dy+zAxis[2]*dz;
      const clipW=-vz||.0001,ndcX=(f/aspect*vx)/clipW,ndcY=(f*vy)/clipW;
      return {x:500+(ndcX*.5+.5)*1000,y:340+(.5-ndcY*.5)*680,z:vz,scale:Math.max(.25,Math.min(3,7.2/(7.2-vz)))};
    };
    const base=feeders.map((feeder,i)=>{
      const connected=feeder.interconnected_directional_value??feeder.directional_value;
      const value=connected==null?0:Math.max(-1,Math.min(1,connected));
      const y=1-(i/Math.max(1,feeders.length-1))*2,ring=Math.sqrt(Math.max(0,1-y*y)),angle=golden*i+.7;
      const p:[number,number,number]=[
        Math.cos(angle)*ring*radius*(1+Math.abs(value)*.12),
        y*radius+value*.38,
        Math.sin(angle)*ring*radius+value*.28
      ];
      return p;
    });
    const nodes=base.map((p,i)=>({id:feeders[i].key,point:project(p),world:p,
      radius:.105+Math.max(0,Math.min(1,feeders[i].quality))*.004}));
    const center=project([0,0,0]);
    const add=(a:number[],b:number[])=>a.map((v,i)=>v+b[i]),mul=(a:number[],k:number)=>a.map(v=>v*k),mid=(a:number[],b:number[])=>mul(add(a,b),.5);
    const cross3=cross;
    const edges:Array<{d:string;opacity:number;key:string}>=[];
    const control=(a:number[],b:number[],index:number)=>{
      const direction=norm(b.map((v,i)=>v-a[i]));
      let normal=norm(cross3(direction,[.23,1,.31]));
      if(!Number.isFinite(normal[0])||Math.hypot(...normal)<.1)normal=norm(cross3(direction,[1,0,0]));
      const outward=norm(mid(a,b));
      return add(mid(a,b),add(mul(normal,.52*(index%2?-1:1)),mul(outward,.12)));
    };
    const curve=(a:number[],c:number[],b:number[],t:number)=>{
      const u=1-t;return a.map((v,i)=>v*u*u+2*c[i]*u*t+b[i]*t*t);
    };
    const feederLinks=hierarchy?.feeder_relationship_states??[];
    const feederLinkByKey=new Map<string,HierarchyRelationshipView>(feederLinks.map(link=>[link.source_key+"->"+link.target_key,link] as const));
    const learnedStrength=(left:string,right:string)=>{
      const source=left.replace(/^feeder:/,""),target=right.replace(/^feeder:/,"");
      const forward=feederLinkByKey.get(source+"->"+target);
      const reverse=feederLinkByKey.get(target+"->"+source);
      return Math.max(forward?forward.weight*forward.confidence:0,reverse?reverse.weight*reverse.confidence:0);
    };
    let edgeIndex=0;
    for(let i=0;i<nodes.length;i++)for(let j=i+1;j<nodes.length;j++){
      const c=control(nodes[i].world,nodes[j].world,edgeIndex),samples=Array.from({length:25},(_,k)=>project(curve(nodes[i].world,c,nodes[j].world,k/24)));
      const strength=learnedStrength("feeder:"+feeders[i].key,"feeder:"+feeders[j].key);
      edges.push({key:"peer-"+i+"-"+j,d:samples.map((p,k)=>(k?"L":"M")+p.x.toFixed(2)+" "+p.y.toFixed(2)).join(" "),opacity:.04+strength*.72});
      edgeIndex++;
    }
    const spokes=nodes.map((node,i)=>({key:"spoke-"+i,d:"M"+center.x+" "+center.y+" L"+node.point.x+" "+node.point.y,
      opacity:.08+Math.max(0,Math.min(1,feeders[i].learned_influence*feeders[i].quality))*.78}));
    // Desktop's three orthogonal 2.85-radius guide planes.
    const guides=Array.from({length:3},(_,plane)=>{
      const pts=Array.from({length:97},(_,step)=>{
        const a=step/96*Math.PI*2,r=2.85;
        const p=plane===0?[Math.cos(a)*r,Math.sin(a)*r*.55,0]:plane===1?[Math.cos(a)*r*.55,0,Math.sin(a)*r]:[0,Math.cos(a)*r,Math.sin(a)*r*.55];
        return project(p);
      });
      return {key:"guide-"+plane,d:pts.map((p,k)=>(k?"L":"M")+p.x.toFixed(2)+" "+p.y.toFixed(2)).join(" ")};
    });
    const flowPhase=((clock()*.00018)%1);
    return {nodes,center,edges,spokes,guides,flowPhase};
  },[feeders,width,camera,hierarchy,mainstreamKey]);
  const panResponder=useMemo(()=>PanResponder.create({
    onStartShouldSetPanResponder:()=>true,
    onMoveShouldSetPanResponder:()=>true,
    onPanResponderGrant:e=>{drag.current={x:e.nativeEvent.pageX,y:e.nativeEvent.pageY,lastX:e.nativeEvent.pageX,lastY:e.nativeEvent.pageY,moved:false};},
    onPanResponderMove:e=>{
      const d=drag.current;if(!d)return;
      const dx=e.nativeEvent.pageX-d.lastX,dy=e.nativeEvent.pageY-d.lastY;
      if(Math.abs(e.nativeEvent.pageX-d.x)+Math.abs(e.nativeEvent.pageY-d.y)>4)d.moved=true;
      setCamera(c=>({ ...c,yaw:c.yaw+dx*.008,pitch:Math.max(-1.22,Math.min(1.22,c.pitch+dy*.008)) }));
      d.lastX=e.nativeEvent.pageX;d.lastY=e.nativeEvent.pageY;
    },
    onPanResponderRelease:()=>{drag.current=null;},
    onPanResponderTerminate:()=>{drag.current=null;}
  }),[]);
  const ordered=geometry.nodes.map((node,index)=>({node,index})).sort((a,b)=>a.node.point.z-b.node.point.z);
  return <View {...panResponder.panHandlers} style={{height:360,width:"100%",backgroundColor:"#0B0E11",overflow:"hidden"}}>
    <Svg width="100%" height="360" viewBox="0 0 1000 680">
      <Defs><RadialGradient id="qoinFeederNode" cx="35%" cy="28%" r="75%"><Stop offset="0%" stopColor="#FFF2B2"/><Stop offset="42%" stopColor="#F0B90B"/><Stop offset="100%" stopColor="#9A6B00"/></RadialGradient><RadialGradient id="qoinFeederGlow"><Stop offset="0%" stopColor="#F0B90B" stopOpacity=".30"/><Stop offset="100%" stopColor="#F0B90B" stopOpacity="0"/></RadialGradient></Defs>
      {geometry.guides.map(g=><Path key={g.key} d={g.d} fill="none" stroke="#386EA8" strokeOpacity={.16} strokeWidth={1.2}/>)}
      {geometry.edges.map(edge=><Path key={edge.key} d={edge.d} fill="none" stroke="#F0B90B" strokeOpacity={edge.opacity} strokeWidth={1.4}/>)}
      {geometry.spokes.map(spoke=><Path key={spoke.key} d={spoke.d} fill="none" stroke="#F0B90B" strokeOpacity={spoke.opacity} strokeWidth={1.8}/>)}
      <Circle cx={geometry.center.x} cy={geometry.center.y} r={54} fill="url(#qoinFeederGlow)"/>
      <Circle cx={geometry.center.x} cy={geometry.center.y} r={19} fill="url(#qoinFeederNode)" stroke="#FFE08A" strokeWidth={1}/>
      <SvgText x={geometry.center.x} y={geometry.center.y+4} fill="#0B0E11" fontSize={12} fontWeight="900" textAnchor="middle">MAIN</SvgText>
      {ordered.map(({node,index})=><G key={node.id}>
        <Circle cx={node.point.x} cy={node.point.y} r={Math.max(7,node.radius*100)} fill="url(#qoinFeederGlow)"/>
        <Circle cx={node.point.x} cy={node.point.y} r={Math.max(4,node.radius*100)} fill="url(#qoinFeederNode)" stroke="#FFE08A" strokeOpacity={.9} strokeWidth={1.2}/>
        <SvgText x={node.point.x} y={node.point.y+node.radius*100+28} fill="#EAECEF" fillOpacity={Math.max(.38,Math.min(1,1.05-Math.max(0,node.point.z)*.35))} fontSize={13} fontWeight="600" textAnchor="middle">{node.id}</SvgText>
      </G>)}
    </Svg>
    <View pointerEvents="none" style={{position:"absolute",right:9,bottom:8,backgroundColor:"rgba(11,14,17,.82)",paddingHorizontal:8,paddingVertical:5,borderRadius:8}}>
      <Text style={{color:"#848E9C",fontSize:8}}>DRAG TO ROTATE · MEASURED FEEDERS {feeders.filter(item=>item.normalized_value!=null).length}/{feeders.length}</Text>
    </View>
  </View>;
}
function DetailSheet({decision,vector,frame,marketProfile,feeders,onDismiss}:{decision:QoinVectorDecision|null;vector:MechanicsVector|null;frame:MechanicsFrame;marketProfile?:"forex"|"stocks"|"derivatives";feeders:HierarchyFeederView[];onDismiss:()=>void}){
  const touch=useRef<number|null>(null),candidateProfile=decision?.market_mechanics;
  const isAdaptive=isAdaptiveReplayDecision(decision);
  const profile=!isAdaptive&&(!marketProfile||candidateProfile?.profile===marketProfile)?candidateProfile:null;
  const profileIndex=profile?.feature_names?.indexOf(vector?.name??"")??-1;
  const trace=profile||marketProfile?undefined:decision?.feature_trace?.find(x=>x.name===vector?.name);
  const interactions=vector?frame.wires.filter(w=>w.from===vector.name||w.to===vector.name).sort((a,b)=>Math.abs(b.weight)-Math.abs(a.weight)):[];
  const strategy=decision?.strategy_parameters as {bullish_weights?:Record<string,number>;bearish_weights?:Record<string,number>;feature_scales?:Record<string,number>}|undefined;
  const gates=decision?.diagnostics?Object.entries(decision.diagnostics).filter(([,v])=>typeof v==="boolean"):[];
  const limits=decision?.diagnostics?Object.entries(decision.diagnostics).filter(([k,v])=>typeof v==="number"&&/threshold|limit/i.test(k)):[];
  const composition=decision?.adaptive_v2?.composition;
  const hierarchy = getHierarchySnapshot(decision);
  return <View style={StyleSheet.absoluteFill} pointerEvents="box-none">
    <Pressable style={[StyleSheet.absoluteFill,{backgroundColor:"rgba(100,116,139,0.16)"}]} onPress={onDismiss}/>
    <View style={styles.sheet} onTouchStart={e=>{touch.current=e.nativeEvent.pageY;}} onTouchEnd={e=>{if(!(vector&&feeders.length>0)&&touch.current!=null&&e.nativeEvent.pageY-touch.current>70)onDismiss();touch.current=null;}}>
      <View style={styles.feederModalHeader}><View style={{flex:1,minWidth:0}}><Text style={styles.feederKicker}>FEEDER GEOMETRY · SPACING 3</Text><Text style={styles.feederModalTitle}>{vector?.name.replaceAll("_"," ")??"Mechanics decision"}</Text>{hierarchy?<Text style={styles.feederModalCopy}>Market aggregate {hierarchy.market_normalized_value==null?"UNAVAILABLE":fmt(hierarchy.market_normalized_value,4)} · direction {hierarchy.market_directional_value==null?"—":fmt(hierarchy.market_directional_value,4)}</Text>:null}<Text style={styles.feederModalCopy}>{vector&&feeders.length>0?`Center vector plus ${feeders.length} independently measured feeders. Missing measurements remain unavailable.`:"No feeder definitions are currently published for this discovered variable."}</Text></View><Pressable accessibilityRole="button" accessibilityLabel="Close feeder field" onPress={onDismiss} style={styles.feederClose}><Text style={{color:"#EAECEF",fontSize:23}}>×</Text></Pressable></View>
      {vector&&feeders.length>0?<><FeederCanvas feeders={feeders} width={360} hierarchy={hierarchy} mainstreamKey={vector?.name??""}/><View style={styles.feederFooter}><Text style={styles.feederLegend}>● Mainstream center</Text><Text style={styles.feederLegend}>● Feeder variables</Text><Text style={styles.feederCount}>{feeders.filter(item=>item.normalized_value!=null).length}/{feeders.length} available · unavailable values stay explicit</Text></View><View style={{paddingHorizontal:14,gap:8}}>{feeders.map(feeder=>{const age=hierarchy?.event_time_ms!=null&&feeder.event_time_ms!=null?Math.max(0,hierarchy.event_time_ms-feeder.event_time_ms):null;return <View key={feeder.key} style={{paddingVertical:8,borderBottomWidth:1,borderBottomColor:"#2B3139",gap:3}}><Text style={{color:"#EAECEF",fontSize:11,fontWeight:"700"}}>{feeder.key.replaceAll("_"," ")} · {feeder.normalized_value==null?"UNAVAILABLE":fmt(feeder.normalized_value,4)}</Text><Text style={styles.detailLabel}>{(feeder.status??"missing").toUpperCase()} · Raw normalized {fmt(feeder.normalized_value,4)} · Interconnected {fmt(feeder.interconnected_value,4)} · Direction {feeder.directional_value==null?"—":fmt(feeder.directional_value,4)} · Feeder weight {fmt(feeder.learned_influence,4)} · Quality {fmt(feeder.quality,3)} · Age {age==null?"—":Math.round(age/1000)+"s"}</Text><Text style={styles.detailLabel}>Source: {feeder.source}</Text></View>;})}</View></>:vector?<Text style={styles.detailLabel}>No feeder definitions are published for this discovered variable yet. Its engine measurements and learned interactions remain available below.</Text>:null}
      <ScrollView showsVerticalScrollIndicator contentContainerStyle={{paddingBottom:22}}>{vector&&hierarchy?<View style={{paddingHorizontal:4,paddingTop:10,gap:5}}>
         <Text style={styles.sectionTitle}>Feeder relationship learning</Text>
         {(hierarchy.feeder_relationship_states??[]).filter(link=>feeders.some(feeder=>feeder.key===link.source_key)&&feeders.some(feeder=>feeder.key===link.target_key)).map(link=><View key={link.source_key+"->"+link.target_key} style={styles.detailRow}><Text style={styles.detailLabel}>{link.source_key} → {link.target_key} · {link.status.toUpperCase()}</Text><Text style={styles.detailValue}>S {fmt(link.signed_influence,3)} · W {fmt(link.weight,3)} · C {fmt(link.confidence,3)} · N {link.training.count}/{link.validation_samples}</Text></View>)}
         <Text style={styles.sectionTitle}>Mainstream relationship learning</Text>
         {(hierarchy.mainstream_relationship_states??[]).filter(link=>link.source_key===vector.name||link.target_key===vector.name).map(link=><View key={link.source_key+"->"+link.target_key} style={styles.detailRow}><Text style={styles.detailLabel}>{link.source_key} → {link.target_key} · {link.status.toUpperCase()}</Text><Text style={styles.detailValue}>S {fmt(link.signed_influence,3)} · W {fmt(link.weight,3)} · C {fmt(link.confidence,3)} · N {link.training.count}/{link.validation_samples}</Text></View>)}
       </View>:null}
       
        {vector?<><Text style={styles.sheetTitle}>{vector.name.replaceAll("_"," ")}</Text><View style={styles.detailGrid}>
          {[["Raw value",fmt(vector.rawValue)],["Normalized",fmt(vector.hierarchyNormalizedValue??vector.normalizedValue)],["Hierarchy direction",fmt(vector.hierarchyDirectionalValue??vector.normalizedValue,4)],["Hierarchy coverage",vector.hierarchyCoverage==null?"—":fmt(vector.hierarchyCoverage*100,1)+"%"],["Scale",fmt(vector.scale)],["Clamped",fmt(vector.clampedValue)],["Direction",fmt(vector.direction,4)+" rad"],["Magnitude",fmt(vector.magnitude)],["Weight",fmt(vector.weight)],["Spacing",fmt(vector.spacing)]].map(([label,value])=><View key={label} style={styles.detailCell}><Text style={styles.detailLabel}>{label}</Text><Text style={styles.detailValue}>{value}</Text></View>)}
        </View>{profile&&profileIndex>=0?<Text style={styles.detailLabel}>Market profile: {profile.availability_statuses[profileIndex]||"unavailable"} · attended {fmt(profile.attended_features[profileIndex])} · contribution {fmt(profile.directional_contributions[profileIndex])}</Text>:null}<Text style={styles.sectionTitle}>Interactions</Text>{interactions.length?interactions.map(w=><View style={styles.detailRow} key={w.from+":"+w.to}><Text style={styles.detailLabel}>{w.from} → {w.to}</Text><Text style={styles.detailValue}>{fmt(w.weight)}</Text></View>):<Text style={styles.detailLabel}>No reported interactions for this variable.</Text>}{trace?<Text style={styles.detailLabel}>{trace.transform}</Text>:null}</>
        :<><Text style={styles.sheetTitle}>Decision</Text><View style={styles.detailGrid}>{[["State",profile?.decision??(marketProfile?"WAIT":decision?.decision??decision?.action?.toUpperCase()??"—")],["Signed score",fmt(profile?.score??(marketProfile?undefined:decision?.score))],["Alignment",fmt(profile?.alignment??(marketProfile?undefined:decision?.alignment))],["Coverage",profile?fmt(profile.coverage*100,1)+"%":"—"],["Angle",profile||marketProfile?"—":fmt(decision?.angle_radians)+" rad"]].map(([label,value])=><View key={label} style={styles.detailCell}><Text style={styles.detailLabel}>{label}</Text><Text style={styles.detailValue}>{value}</Text></View>)}</View>
          {profile?<><Text style={styles.sectionTitle}>Market-profile rationale</Text><Text style={styles.detailLabel}>{profile.rationale}</Text><Text style={styles.sectionTitle}>Seven-variable contributions</Text>{profile.feature_names.map((name,index)=><View style={styles.detailRow} key={name}><Text style={styles.detailLabel}>{name.replaceAll("_"," ")} · {profile.availability_statuses[index]||"unavailable"}</Text><Text style={styles.detailValue}>{fmt(profile.directional_contributions[index],4)} · {fmt(profile.attended_features[index],4)}</Text></View>)}</>:marketProfile?<Text style={styles.detailLabel}>Waiting for {marketProfile} market-profile observations. Generic vector signals are not substituted for this market model.</Text>:<>
          <Text style={styles.sectionTitle}>Contributions</Text>{(decision?.feature_trace??[]).map(x=><View style={styles.detailRow} key={x.name}><Text style={styles.detailLabel}>{x.name.replaceAll("_"," ")}</Text><Text style={styles.detailValue}>B {fmt(x.bullish_weighted_term,4)} · S {fmt(x.bearish_weighted_term,4)}</Text></View>)}
          <Text style={styles.sectionTitle}>Strategy weights</Text>{(decision?.feature_trace??[]).map(x=>{const b=strategy?.bullish_weights?.[x.name],s=strategy?.bearish_weights?.[x.name],scale=strategy?.feature_scales?.[x.name];return b==null&&s==null&&scale==null?null:<View style={styles.detailRow} key={x.name}><Text style={styles.detailLabel}>{x.name.replaceAll("_"," ")}</Text><Text style={styles.detailValue}>{b==null?"—":fmt(b,4)} / {s==null?"—":fmt(s,4)} / {scale==null?"—":fmt(scale,4)}</Text></View>;})}
          <Text style={styles.sectionTitle}>Gate diagnostics</Text>{gates.map(([k,v])=><View style={styles.detailRow} key={k}><Text style={styles.detailLabel}>{k.replaceAll("_"," ")}</Text><Text style={styles.detailValue}>{v?"Yes":"No"}</Text></View>)}{limits.map(([k,v])=><View style={styles.detailRow} key={k}><Text style={styles.detailLabel}>{k.replaceAll("_"," ")}</Text><Text style={styles.detailValue}>{fmt(v as number)}</Text></View>)}</>}
          {composition&&Object.values(composition).some(v=>v!=null)?<><Text style={styles.sectionTitle}>Live / learned composition</Text>{Object.entries(composition).filter(([,v])=>v!=null).map(([k,v])=><View style={styles.detailRow} key={k}><Text style={styles.detailLabel}>{k.replaceAll("_"," ")}</Text><Text style={styles.detailValue}>{typeof v==="boolean"?String(v):typeof v==="number"?fmt(v):String(v)}</Text></View>)}</>:null}
        </>}
      </ScrollView>
    </View>
  </View>;
}
export default function MobileMechanicsScreen({decision,marketState,streamStatus,chartMarket,marketProfile:instrumentProfile,mode,demo=false,symbol,title,provider,venue,initialChartOpen=false,historicalReplay=false,replayFrames=[],onBack}:Props){
  const {height,width}=useWindowDimensions(),motion=useRef(createMechanicsMotionState()),raf=useRef<number|null>(null);
  const nowMs=Date.now();
  const stale=!demo&&!historicalReplay&&(streamStatus!=="live"||!marketState?.last_event_ts_ms||marketState.last_event_ts_ms>nowMs+5_000||nowMs-marketState.last_event_ts_ms>120_000);
  const [chartOpen,setChartOpen]=useState(initialChartOpen),[chartCandles,setChartCandles]=useState<Candle[]>([]),[chartHistory,setChartHistory]=useState<QoinHistoricalCandles|null>(null),[chartLoading,setChartLoading]=useState(false),[chartError,setChartError]=useState("");
  useEffect(()=>{if(initialChartOpen)setChartOpen(true);},[initialChartOpen]);
  const [replayIndex,setReplayIndex]=useState(Math.max(0,replayFrames.length-1));
  const replayFrame=historicalReplay&&replayFrames.length?replayFrames[Math.min(replayIndex,replayFrames.length-1)]:null;
  const visibleDecision=useMemo(()=>{
    if(!replayFrame)return decision;
    const source=replayFrame.decision;
    return {symbol,...(source.engine_mechanics??{}),action:source.action,decision_id:source.decision_id,decision:source.action as QoinVectorDecision["decision"],score:source.score??undefined,alignment:source.alignment??undefined,angle_radians:source.angle_radians??undefined,feature_trace:source.feature_trace??[],market_mechanics:source.market_mechanics??null} as QoinVectorDecision;
  },[decision,replayFrame,symbol]);
  const temporalEstimate=visibleDecision?.temporal
    ?? visibleDecision?.market_mechanics?.temporal
    ?? (visibleDecision?.vector_trace?.temporal as NonNullable<QoinVectorDecision["temporal"]>|undefined);
  const edgeLifecycle=visibleDecision?.edge_lifecycle
    ?? visibleDecision?.market_mechanics?.edge_lifecycle
    ?? (visibleDecision?.vector_trace?.edge_lifecycle as NonNullable<QoinVectorDecision["edge_lifecycle"]>|undefined);
  const [selection,setSelection]=useState<MechanicsSelection>(createMechanicsSelection),[frameTick,setFrameTick]=useState(0),[reducedMotion,setReducedMotion]=useState(false);
  useEffect(()=>{
    if(!chartOpen || !historicalReplay){setChartLoading(false);return;}
    let active=true;
    setChartLoading(true);setChartError("");setChartCandles([]);setChartHistory(null);
    getQoinHistoricalCandles(symbol,undefined,"5m",undefined,undefined,50000)
      .then(history=>{if(active){setChartHistory(history);setChartCandles(history.items.map(item=>({time:Math.floor(item.time_ms/1000),open:item.open,high:item.high,low:item.low,close:item.close,volume:item.volume})));}})
      .catch(reason=>{if(active)setChartError(reason instanceof Error?reason.message:"Historical chart data unavailable");})
      .finally(()=>{if(active)setChartLoading(false);});
    return()=>{active=false;};
  },[chartOpen,symbol,historicalReplay]);

  const mechanicsProfile=instrumentProfile??(mode==="Forex"?"forex":mode==="Stocks"?"stocks":mode==="Derivatives"?"derivatives":undefined);
  const frame=useMemo(()=>{
    if(visibleDecision && isAdaptiveReplayDecision(visibleDecision)&&!visibleDecision.feature_names?.length)return {vectors:[],wires:[]};
    const base=buildMechanicsFrame(visibleDecision,mechanicsProfile);
    const adaptive=visibleDecision as AdaptiveReplayDecision|null;
    const positions=adaptive?.variable_positions??adaptive?.adaptive_v2?.variable_positions;
    const hierarchy=getHierarchySnapshot(visibleDecision);
    const hierarchyWires=(hierarchy?.mainstream_relationship_states??[])
      .filter(link=>link.status==="active")
      .map(link=>({from:link.source_key,to:link.target_key,
        weight:link.signed_influence*link.weight*link.confidence}));
    const positioned={...base,vectors:base.vectors.map(vector=>{
      const mainstream=hierarchy?.mainstreams?.find(item=>item.key===vector.name);
      const hierarchyFields=mainstream?{
        hierarchyNormalizedValue:mainstream.normalized_value,
        hierarchyDirectionalValue:mainstream.directional_value,
        hierarchyCoverage:mainstream.coverage,
        normalizedValue:mainstream.directional_value,
        magnitude:mainstream.directional_value==null?null:Math.abs(mainstream.directional_value),
      }:{};
      const position=positions?.[vector.name];
      if(!position||!Number.isFinite(position.x)||!Number.isFinite(position.y))return {...vector,...hierarchyFields};
      const origin={x:Math.max(0,Math.min(1,position.x)),y:Math.max(0,Math.min(1,position.y))};
      const signed=mainstream?.directional_value;
      const length=signed==null?(vector.magnitude==null?0:Math.max(0,Math.min(1,Math.abs(vector.magnitude)))*0.18):Math.abs(signed)*0.18;
      const direction= signed==null?vector.direction:(signed<0?(vector.direction==null?Math.PI:vector.direction+Math.PI):vector.direction);
      const end=direction==null?origin:{x:origin.x+Math.cos(direction)*length,y:origin.y+Math.sin(direction)*length};
      return {...vector,...hierarchyFields,origin,end};
    })};
    return Array.isArray(hierarchy?.mainstream_relationship_states)
      ?{...positioned,wires:hierarchyWires}:positioned;
  },[visibleDecision,mechanicsProfile]);
  const displayFrame=useMemo(()=>getMechanicsMotionFrame(motion.current,clock()),[frameTick,frame]);
  const selected=selection.selectedId?frame.vectors.find(v=>v.name===selection.selectedId)??null:null;
  const selectedFeeders = selected
    ? getHierarchySnapshot(visibleDecision)?.feeders.filter(feeder => feeder.mainstream_key === selected.name) ?? []
    : [];
  const measuredVariableCount=frame.vectors.filter(vector=>
    vector.hierarchyNormalizedValue!=null||vector.normalizedValue!=null||vector.rawValue!=null
  ).length;
  useEffect(()=>{let active=true;AccessibilityInfo.isReduceMotionEnabled().then(v=>{if(active)setReducedMotion(v);}).catch(()=>undefined);const sub=AccessibilityInfo.addEventListener("reduceMotionChanged",setReducedMotion);return()=>{active=false;sub.remove();};},[]);
  useEffect(()=>{if(raf.current!=null)cancelAnimationFrame(raf.current);const now=clock();
    if(stale){const seeded=motion.current.to?motion.current:updateMechanicsMotion(motion.current,frame,now,0);motion.current=markMechanicsStale(seeded,now);setFrameTick(v=>v+1);return;}
    motion.current=resumeMechanicsMotion(motion.current);motion.current=updateMechanicsMotion(motion.current,frame,now,reducedMotion?0:undefined);
    const draw=(timestamp:number)=>{setFrameTick(v=>v+1);if(mechanicsMotionIsActive(motion.current,timestamp))raf.current=requestAnimationFrame(draw);else raf.current=null;};
    setFrameTick(v=>v+1);if(motion.current.duration>0)raf.current=requestAnimationFrame(draw);
    return()=>{if(raf.current!=null)cancelAnimationFrame(raf.current);};
  },[frame,stale,reducedMotion]);
  const [executionAttempts,setExecutionAttempts]=useState<QoinDecisionExecutionAttempt[]>([]);
  const [accountExecutionAttempts,setAccountExecutionAttempts]=useState<Record<string,QoinDecisionExecutionAttempt[]>>({});
  const accountDecisions=Object.values(visibleDecision?.account_adaptive_decisions??{});
  const accountDecisionIdsKey=accountDecisions.map(item=>item.decision_record_id).filter((id):id is string=>!!id).join("|");
  const [temporalCalibration,setTemporalCalibration]=useState<QoinTemporalCalibration|null>(null);
  useEffect(()=>{
    let active=true;
    const instrumentId=visibleDecision?.market_mechanics?.instrument_id;
    const venueId=visibleDecision?.venue;
    if(historicalReplay||!instrumentId||!venueId){setTemporalCalibration(null);return()=>{active=false;};}
    const load=()=>getQoinAdaptiveTemporalHistory(instrumentId,venueId,20)
      .then(response=>{if(active)setTemporalCalibration(response.temporal_calibration??null);})
      .catch(()=>{if(active)setTemporalCalibration(null);});
    load();const timer=setInterval(load,15000);
    return()=>{active=false;clearInterval(timer);};
  },[historicalReplay,visibleDecision?.market_mechanics?.instrument_id,visibleDecision?.venue]);
  useEffect(()=>{
    let active=true;
    if(historicalReplay||!visibleDecision?.decision_id){setExecutionAttempts([]);return()=>{active=false;};}
    const loadExecutionAttempts=()=>{
      getQoinDecisionExecutionAttempts(visibleDecision.decision_id!)
        .then(response=>{if(active)setExecutionAttempts(response.items??[]);})
        .catch(()=>{if(active)setExecutionAttempts([]);});
    };
    loadExecutionAttempts();
    const timer=setInterval(loadExecutionAttempts,5000);
    return()=>{active=false;clearInterval(timer);};
  },[historicalReplay,visibleDecision?.decision_id]);
  useEffect(()=>{
    let active=true;
    const ids=accountDecisionIdsKey?accountDecisionIdsKey.split("|"):[];
    if(historicalReplay||!ids.length){setAccountExecutionAttempts({});return()=>{active=false;};}
    const load=()=>{
      Promise.all(ids.map(async id=>{
        try{const response=await getQoinDecisionExecutionAttempts(id);return [id,response.items??[]] as const;}
        catch{return [id,[]] as const;}
      })).then(items=>{if(active)setAccountExecutionAttempts(Object.fromEntries(items));});
    };
    load();const timer=setInterval(load,5000);
    return()=>{active=false;clearInterval(timer);};
  },[historicalReplay,accountDecisionIdsKey]);
  const replayExecution=replayFrame?.decision.execution??null;
  const candidateProfileDecision=visibleDecision?.market_mechanics;
  const adaptiveReplay=visibleDecision as AdaptiveReplayDecision|null;
  const isAdaptiveReplay=isAdaptiveReplayDecision(visibleDecision);
  const activeProfileDecision=mechanicsProfile&&candidateProfileDecision?.profile===mechanicsProfile?candidateProfileDecision:null;
  const decisionAction=String(isAdaptiveReplay?(adaptiveReplay?.action??visibleDecision?.decision??""):(mechanicsProfile?(activeProfileDecision?.decision??""):(visibleDecision?.decision??visibleDecision?.action??""))).toUpperCase();
  const outcome=decisionAction==="BUY"||decisionAction==="SELL"?decisionAction.toLowerCase():null;
  return <View style={styles.screen}>
    {historicalReplay ? <View style={{position:"absolute",top:8,left:12,right:12,zIndex:5,flexDirection:"row",alignItems:"center",justifyContent:"space-between",padding:9,borderRadius:12,backgroundColor:"#0B0E11"}}>
      <Pressable onPress={onBack} accessibilityRole="button"><Text style={{color:"#F0B90B",fontWeight:"800",fontSize:11}}>‹ Back to replay</Text></Pressable>
      <Text style={{color:"#848E9C",fontSize:9}}>{replayFrame ? new Date(replayFrame.event_ts_ms).toLocaleString() : visibleDecision?.window_end_ms ? new Date(visibleDecision.window_end_ms).toLocaleString() : visibleDecision?.decision_id ? "Stored decision snapshot" : "No replay data"}</Text>
      <View style={{flexDirection:"row",alignItems:"center",gap:8}}>
        <Pressable accessibilityRole="button" accessibilityLabel="Open price chart" onPress={()=>setChartOpen(true)} style={styles.chartTrigger}><Svg width={19} height={19} viewBox="0 0 24 24" fill="none" stroke="#848E9C" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round"><Path d="M3 19.5h18M5 16l4-4 3 2 7-7M15 7h4v4"/></Svg></Pressable>
        {replayFrames.length ? <><Pressable disabled={replayIndex<=0} onPress={()=>setReplayIndex(i=>Math.max(0,i-1))}><Text style={{color:replayIndex<=0?"#B7C0CC":"#F0B90B",fontWeight:"800"}}>‹</Text></Pressable><Text style={{color:"#848E9C",fontSize:9}}>{replayIndex+1}/{replayFrames.length}</Text><Pressable disabled={replayIndex>=replayFrames.length-1} onPress={()=>setReplayIndex(i=>Math.min(replayFrames.length-1,i+1))}><Text style={{color:replayIndex>=replayFrames.length-1?"#B7C0CC":"#F0B90B",fontWeight:"800"}}>›</Text></Pressable></> : <Text style={{color:"#848E9C",fontSize:8}}>Snapshot only · no stored frame stream</Text>}
      </View>
    </View> : null}
    {!historicalReplay?<View style={{position:"absolute",top:8,left:14,right:14,zIndex:5,height:38,flexDirection:"row",alignItems:"center",gap:14,backgroundColor:"transparent"}}>
      <Pressable onPress={onBack} accessibilityRole="button" accessibilityLabel="Back" hitSlop={12}><Text style={{color:"#F0B90B",fontSize:25,fontWeight:"500"}}>‹</Text></Pressable>
      <View style={{flex:1,minWidth:0,flexDirection:"row",alignItems:"center",gap:8}}>{mechanicsProviderLogoUrl(provider,venue) ? <Image source={{uri:mechanicsProviderLogoUrl(provider,venue)}} style={{width:26,height:26,borderRadius:13,backgroundColor:"#FFFFFF"}} resizeMode="contain" /> : <View style={{width:26,height:26,borderRadius:13,backgroundColor:"#181A20",alignItems:"center",justifyContent:"center"}}><Text style={{color:"#F0B90B",fontSize:11,fontWeight:"800"}}>{(provider||venue||title||symbol).slice(0,1).toUpperCase()}</Text></View>}<Text numberOfLines={1} style={{color:"#EAECEF",fontSize:14,fontWeight:"700",flex:1}}>{title || symbol}</Text></View>
      {outcome?<Text style={{color:"#F0B90B",fontSize:12,fontWeight:"800",letterSpacing:1,textTransform:"lowercase"}}>{outcome}</Text>:null}
      <Pressable accessibilityRole="button" accessibilityLabel="Open price chart" onPress={()=>setChartOpen(true)} style={styles.chartTrigger}><Svg width={19} height={19} viewBox="0 0 24 24" fill="none" stroke="#848E9C" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round"><Path d="M3 19.5h18M5 16l4-4 3 2 7-7M15 7h4v4"/></Svg></Pressable>
    </View>:null}
    <View style={{flex:1,justifyContent:"center",paddingHorizontal:10,paddingTop:historicalReplay?52:52,paddingBottom:76}}>
      {frame.vectors.length>0
        ? <View>
            <VectorCanvas frame={displayFrame} selectedId={selection.selectedId} onSelect={name=>setSelection(s=>selectMechanicsVector(s,name))} width={width} height={Math.max(260,Math.min(height-245,width*0.72))} replayPositions={replayFrame?.mechanics_3d} outcome={decisionAction}/>
            <Text style={{color:"#848E9C",fontSize:8,textAlign:"center",marginTop:2}}>BACKEND MEASUREMENTS {measuredVariableCount}/{frame.vectors.length}{measuredVariableCount===0?" · SCHEMA ONLY, NO CURRENT READINGS":""}</Text>
          </View>
        : <View style={{height:Math.max(260,Math.min(height-245,width*0.72)),alignItems:"center",justifyContent:"center",paddingHorizontal:28}}>
            <Text style={{color:"#F0B90B",fontSize:11,fontWeight:"800",letterSpacing:1}}>NO BACKEND MEASUREMENTS</Text>
            <Text style={{color:"#848E9C",fontSize:10,textAlign:"center",lineHeight:16,marginTop:9}}>The provider has not supplied a discovered Mechanics schema and measured observations for this instrument yet. No placeholder variables or synthetic readings are shown.</Text>
          </View>}
    </View>
    <View style={{paddingHorizontal:16,paddingVertical:8,gap:4}}>
      <Text style={{color:"#F0B90B",fontSize:11,fontWeight:"800"}}>{frame.vectors.length ? (String(visibleDecision?.decision??visibleDecision?.action??"WAIT").toUpperCase().startsWith("CLOSE")?"CLOSE":String(visibleDecision?.decision??visibleDecision?.action??"WAIT").toUpperCase())+" · "+(historicalReplay?"SIMULATED EXECUTION":"BACKEND MEASUREMENTS") : "WAITING FOR PROVIDER-BACKED MEASUREMENTS"}</Text>
      {historicalReplay ? <Text style={{color:"#EAECEF",fontSize:11}}>{formatReplayExecutionOutcome(replayExecution)}</Text>
      : executionAttempts.length ? <Text style={{color:"#EAECEF",fontSize:11}}>Legacy diagnostic attempts: {formatDecisionExecutionOutcome(executionAttempts)}</Text>
      : <Text style={{color:"#848E9C",fontSize:11}}>Non-authoritative market context; account execution is shown separately below.</Text>}
    </View>
    <ScrollView style={styles.measurementsScroll} contentContainerStyle={styles.measurementsContent} showsVerticalScrollIndicator={false}>
      {accountDecisions.length>0?<View style={styles.temporalPanel}>
        <View style={styles.temporalHeading}><Text style={styles.temporalTitle}>Account decisions</Text><Text style={styles.temporalStatus}>Independent state</Text></View>
        {accountDecisions.map((item,index)=><View key={(item.broker_id??"broker")+":"+(item.account_id??"account")+":"+index} style={styles.temporalEdge}>
          <Text style={styles.temporalLabel}>{item.broker_id??"Broker"} · {item.account_id??"Account"}</Text>
          <Text style={styles.temporalValue}>{String(item.action??"WAIT").toUpperCase()} · score {item.score==null?"—":fmt(item.score,4)}</Text>
          <Text style={styles.temporalMeta}>Edge {item.edge_lifecycle?.lifecycle_status??"unavailable"} · {item.edge_execution_eligible?"eligible":"not eligible"}</Text>
          <Text style={styles.temporalMeta}>{item.decision_record_id&&(accountExecutionAttempts[item.decision_record_id]?.length??0)?formatDecisionExecutionOutcome(accountExecutionAttempts[item.decision_record_id]):"No account execution attempt recorded."}</Text>
        </View>)}
      </View>:null}
      {temporalEstimate?<View style={styles.temporalPanel}>
        <View style={styles.temporalHeading}><Text style={styles.temporalTitle}>Adaptive time</Text><Text style={styles.temporalStatus}>{temporalEstimate.lifecycle_status.replaceAll("_"," ")}</Text></View>
        {edgeLifecycle?<View style={styles.temporalEdge}>
          <Text style={styles.temporalLabel}>Edge {edgeLifecycle.edge_id.slice(0,10)} · generation {edgeLifecycle.generation}</Text>
          <Text style={styles.temporalValue}>{edgeLifecycle.direction.toUpperCase()} · strength {(edgeLifecycle.strength*100).toFixed(0)}% · peak {(edgeLifecycle.maximum_strength*100).toFixed(0)}%</Text>
          <Text style={styles.temporalMeta}>Maturity {(edgeLifecycle.maturity*100).toFixed(0)}% · decay {(edgeLifecycle.decay_progression*100).toFixed(0)}% · remaining {edgeLifecycle.estimated_remaining_validity_windows} windows</Text>
          <Text style={styles.temporalMeta}>Scale disagreement {edgeLifecycle.conflicting_scales?"detected":"not detected"}</Text>
          <Text style={styles.temporalMeta}>Data {edgeLifecycle.data_availability_status.replaceAll("_"," ").toLowerCase()} · missed windows {edgeLifecycle.missed_observation_windows}</Text>
          {edgeLifecycle.scales.map(scale=><Text key={scale.name} style={styles.temporalMeta}>{scale.name}: {scale.observations} observations · confidence {(scale.confidence*100).toFixed(0)}% · stability {(scale.relationship_stability*100).toFixed(0)}% · timely {scale.successful_outcomes}/{scale.completed_outcomes}</Text>)}
        </View>:null}
        <View style={styles.temporalGrid}>
          <View><Text style={styles.temporalLabel}>Learn</Text><Text style={styles.temporalValue}>{temporalEstimate.learning_horizon_windows} windows</Text></View>
          <View><Text style={styles.temporalLabel}>Observe</Text><Text style={styles.temporalValue}>{temporalEstimate.observation_horizon_windows} windows</Text></View>
          <View><Text style={styles.temporalLabel}>Decide</Text><Text style={styles.temporalValue}>{temporalEstimate.decision_horizon_windows} windows</Text></View>
          <View><Text style={styles.temporalLabel}>Edge validity</Text><Text style={styles.temporalValue}>{temporalEstimate.edge_validity_horizon_windows||"—"} windows</Text></View>
        </View>
        <Text style={styles.temporalMeta}>Confidence {(temporalEstimate.temporal_confidence*100).toFixed(0)}% · Uncertainty {(temporalEstimate.temporal_uncertainty*100).toFixed(0)}% · {temporalEstimate.dominant_scale} scale</Text>
        {temporalCalibration?<Text style={styles.temporalMeta}>Calibration {temporalCalibration.completed_edges} edges · matured {temporalCalibration.maturity_timing_observations ?? 0} · time-to-peak {temporalCalibration.peak_timing_observations ? temporalCalibration.mean_time_to_peak_windows.toFixed(2)+" windows" : "pending"} · timely {temporalCalibration.timely_decisions} · late {temporalCalibration.late_decisions} · unpromoted {temporalCalibration.unpromoted_expired_edges}</Text>:<Text style={styles.temporalMeta}>Temporal outcome calibration awaiting completed edges</Text>}
      </View>:null}
      <VariableMeasurements frame={frame}/>
      {historicalReplay || demo ? <Text style={styles.measurementsFootnote}>{demo ? "Demo data · broker execution is disabled." : "Historical replay · broker execution is disabled."}</Text> : null}
    </ScrollView>
    {!historicalReplay && !demo ? <View accessibilityLabel="Live order placement disabled in mock and demo builds" style={styles.executionDisabledNotice}><Text style={styles.executionDisabledTitle}>LIVE EXECUTION DISABLED</Text><Text style={styles.executionDisabledCopy}>This mobile parity build is research-only. Broker order submission is disabled; no real orders are sent from Mechanics.</Text></View> : null}
    {selection.modalOpen?<DetailSheet decision={visibleDecision} vector={selected} frame={frame} marketProfile={isAdaptiveReplay?undefined:mechanicsProfile} feeders={selectedFeeders} onDismiss={()=>setSelection(dismissMechanicsSelection())}/>:null}
    {chartOpen?<View style={styles.chartOverlay} accessibilityViewIsModal>
      <Pressable style={StyleSheet.absoluteFill} onPress={()=>setChartOpen(false)} accessibilityRole="button" accessibilityLabel="Close chart"/>
      <View style={styles.chartSheet}>
        <View style={styles.chartHeader}>
          <View><Text style={styles.chartEyebrow}>{historicalReplay ? "HISTORICAL MARKET CHART · 5 MINUTE BARS" : "LIVE MARKET CHART · TRADINGVIEW"}</Text><Text style={styles.chartTitle}>{symbol}</Text></View>
          <Pressable onPress={()=>setChartOpen(false)} accessibilityRole="button" accessibilityLabel="Close chart" style={styles.chartClose}><Text style={styles.chartCloseText}>×</Text></Pressable>
        </View>
        <ScrollView style={styles.chartContent} contentContainerStyle={styles.chartContentInner} showsVerticalScrollIndicator={false}>
          {!historicalReplay ? <TradingViewChart symbol={symbol} market={chartMarket ?? mode}/> : chartLoading?<Text style={styles.chartMessage}>Loading market history…</Text>:chartError?<Text style={styles.chartMessage}>{chartError}</Text>:chartCandles.length===0?<Text style={styles.chartMessage}>No stored market candles are available for this instrument yet.</Text>:<CandleChart candles={chartCandles} width={Math.max(240,width-32)} height={Math.max(420,Math.floor(height*0.76))}/>}
          {historicalReplay ? chartHistory ? <Text style={styles.chartFootnote}>{chartHistory.event_count.toLocaleString()} source events · {chartHistory.bar_count.toLocaleString()} bars · {chartHistory.source} · {chartHistory.first_event_ts_ms ? new Date(chartHistory.first_event_ts_ms).toLocaleString() : "start unavailable"} – {chartHistory.last_event_ts_ms ? new Date(chartHistory.last_event_ts_ms).toLocaleString() : "end unavailable"}{chartHistory.truncated ? " · result capped at 50,000 events" : ""}</Text> : <Text style={styles.chartFootnote}>Historical market events · source data only</Text> : null}{historicalReplay && chartHistory?.volume_note ? <Text style={styles.chartFootnote}>{chartHistory.volume_note}</Text> : null}
        </ScrollView>
      </View>
    </View>:null}
  </View>;
}
const styles=StyleSheet.create({
  screen:{flex:1,backgroundColor:"transparent",paddingTop:0,borderWidth:0,borderColor:"transparent"},
  measurementsScroll:{maxHeight:196,flexGrow:0,marginHorizontal:14,marginBottom:8},
  temporalPanel:{marginBottom:10,paddingHorizontal:2,paddingVertical:8,gap:8,borderWidth:0,backgroundColor:"transparent"},
  temporalHeading:{flexDirection:"row",alignItems:"center",justifyContent:"space-between"},
  temporalEdge:{gap:3,paddingVertical:4,borderWidth:0,backgroundColor:"transparent"},

  temporalTitle:{color:"#EAECEF",fontSize:10,fontWeight:"800"},
  temporalStatus:{color:"#F0B90B",fontSize:8,fontWeight:"700",textTransform:"capitalize"},
  temporalGrid:{flexDirection:"row",flexWrap:"wrap",gap:8},
  temporalGridCell:{width:"48%"},
  temporalLabel:{color:"#848E9C",fontSize:8},
  temporalValue:{color:"#EAECEF",fontSize:9,fontWeight:"700",fontVariant:["tabular-nums"]},
  temporalMeta:{color:"#848E9C",fontSize:8},

  measurementsContent:{paddingBottom:4},
  measurements:{backgroundColor:"transparent",borderWidth:0,borderColor:"transparent",borderRadius:0,paddingHorizontal:2,paddingTop:8},
  measurementsHeader:{flexDirection:"row",alignItems:"center",justifyContent:"space-between",marginBottom:10},
  measurementsTitle:{color:"#EAECEF",fontSize:12,fontWeight:"800"},
  measurementsCount:{color:"#F0B90B",fontSize:9,fontWeight:"800",fontVariant:["tabular-nums"]},
  measurementLabels:{flexDirection:"row",alignItems:"center",gap:5,marginBottom:5},
  measurementColumnLabel:{flex:1,color:"#848E9C",fontSize:7,fontWeight:"800",textAlign:"right",letterSpacing:.25},
  measurementRow:{minHeight:25,flexDirection:"row",alignItems:"center",gap:5},
  measurementName:{color:"#EAECEF",fontSize:9,fontWeight:"600",textTransform:"capitalize"},
  measurementValue:{flex:1,color:"#B7BDC6",fontSize:8,textAlign:"right",fontVariant:["tabular-nums"]},
  executionDisabledNotice: { gap: 5, paddingVertical: 10, paddingHorizontal: 12, borderWidth: 1, borderColor: "#2B3139", backgroundColor: "#181A20" },
  executionDisabledTitle: { color: "#F0B90B", fontSize: 9, fontWeight: "800", letterSpacing: 0.8 },
  executionDisabledCopy: { color: "#848E9C", fontSize: 10, lineHeight: 15 },
  measurementsFootnote:{color:"#848E9C",fontSize:8,marginTop:7},

  decisionStrip:{position:"absolute",left:10,right:10,bottom:12,minHeight:54,flexDirection:"row",alignItems:"center",justifyContent:"space-between",flexWrap:"wrap",borderWidth:0,borderColor:"transparent",borderRadius:0,backgroundColor:"transparent"},
  decisionState:{color: "#F0B90B",fontSize:10,fontWeight:"800"},stripText:{color: "#848E9C",fontSize:8},stripValue:{color: "#EAECEF",fontSize:8,fontWeight:"700"},stale:{color:"#F6465D",fontSize:7,fontWeight:"800"},
  sheet:{position:"absolute",left:0,right:0,bottom:0,height:"50%",maxHeight:"82%",minHeight:280,paddingHorizontal:16,paddingTop:0,paddingBottom:Math.max(24,30),borderTopWidth:1,borderColor:"#2B3139",borderTopLeftRadius:20,borderTopRightRadius:20,overflow:"hidden",backgroundColor:"#0B0E11"},
  feederModalHeader:{flexDirection:"row",alignItems:"center",gap:12,paddingTop:16,paddingBottom:13,borderBottomWidth:1,borderBottomColor:"#2B3139"},feederKicker:{color:"#F0B90B",fontSize:9,fontWeight:"800",letterSpacing:1},feederModalTitle:{color:"#EAECEF",fontSize:17,fontWeight:"700",marginTop:4,textTransform:"capitalize"},feederModalCopy:{color:"#848E9C",fontSize:9,lineHeight:14,marginTop:4},feederClose:{width:34,height:34,alignItems:"center",justifyContent:"center"},feederFooter:{flexDirection:"row",flexWrap:"wrap",alignItems:"center",gap:10,paddingVertical:10,borderBottomWidth:1,borderBottomColor:"#2B3139"},feederLegend:{color:"#848E9C",fontSize:8},feederCount:{color:"#EAECEF",fontSize:8,fontWeight:"700"},
  handle:{width:42,height:4,alignSelf:"center",marginBottom:15,borderRadius:4,backgroundColor: "#2B3139"},
  sheetTitle:{color: "#EAECEF",fontSize:17,fontWeight:"800",marginBottom:14,textTransform:"capitalize"},detailGrid:{flexDirection:"row",flexWrap:"wrap",gap:10},detailCell:{width:"47%",gap:4},detailLabel:{color: "#848E9C",fontSize:9},detailValue:{color: "#EAECEF",fontSize:10,fontWeight:"700",fontVariant:["tabular-nums"]},sectionTitle:{color: "#F0B90B",fontSize:10,fontWeight:"800",marginTop:17,marginBottom:7},detailRow:{flexDirection:"row",justifyContent:"space-between",gap:12,paddingVertical:8,borderBottomWidth:0,borderBottomColor:"transparent"},
  chartTrigger:{width:34,height:34,alignItems:"center",justifyContent:"center",borderRadius:17},
  chartOverlay:{...StyleSheet.absoluteFillObject,zIndex:30,elevation:30,justifyContent:"flex-end",backgroundColor:"rgba(0,0,0,0.58)"},
  chartSheet:{width:"100%",height:"50%",maxHeight:"82%",minHeight:280,borderTopLeftRadius:20,borderTopRightRadius:20,overflow:"hidden",paddingTop:13,paddingBottom:0,backgroundColor:"#0B0E11"},
  chartHeader:{flexDirection:"row",flex:0,alignItems:"center",justifyContent:"space-between",paddingHorizontal:16,paddingBottom:12},
  chartContent:{flex:1,minHeight:0},
  chartContentInner:{flexGrow:1,paddingHorizontal:14,paddingBottom:Math.max(20,30)},
  chartEyebrow:{color:"#848E9C",fontSize:8,fontWeight:"900",letterSpacing:1.2},chartTitle:{color:"#EAECEF",fontSize:15,fontWeight:"800",marginTop:3},
  chartClose:{width:32,height:32,borderRadius:16,backgroundColor:"#181A20",alignItems:"center",justifyContent:"center"},chartCloseText:{color:"#EAECEF",fontSize:23,lineHeight:26},
  chartMessage:{flex:1,minHeight:180,textAlign:"center",textAlignVertical:"center",color:"#848E9C",fontSize:11},chartFootnote:{marginTop:10,color:"#848E9C",fontSize:9},
  nav:{position:"absolute",bottom:14,alignSelf:"center",flexDirection:"row",alignItems:"center",gap:5,padding:5,borderRadius:999,borderWidth:1,borderColor: "#2B3139",backgroundColor: "#0B0E11",elevation:9},
  navItem:{width:43,height:43,alignItems:"center",justifyContent:"center",borderRadius:999},navActive:{backgroundColor: "#181A20"},navText:{color: "#848E9C",fontSize:17},navTextActive:{color: "#F0B90B"},
});
