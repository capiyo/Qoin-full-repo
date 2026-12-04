import { useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import {
  buildMechanicsFrame, createMechanicsMotionState, createMechanicsSelection, findMechanicsVectorAtPoint,
  dismissMechanicsSelection, getMechanicsMotionFrame, markMechanicsStale,
  resumeMechanicsMotion, selectMechanicsDecision, selectMechanicsVector,
  updateMechanicsMotion, mechanicsMotionIsActive, type MechanicsFrame, type MechanicsSelection, type MechanicsVector,
} from "@qoin/core";
import type { QoinVectorDecision, QoinMarketState } from "@qoin/core";
import { DemoMechanicsChats } from "./DemoContent";
import TradingChart from "./TradingChart";
import LiveTradingPanel from "./LiveTradingPanel";

type Props = { decision: QoinVectorDecision | null; marketState?: QoinMarketState | null; streamStatus: string; symbol: string; instrumentId?: string; market: string; name: string; onBack: () => void; };
const fmt = (value: number | null | undefined, digits = 5) => value == null || !Number.isFinite(value) ? "—" : value.toFixed(digits);

function arrow(ctx: CanvasRenderingContext2D, a: {x:number;y:number}, b: {x:number;y:number}, color: string, width: number) {
  const angle = Math.atan2(b.y-a.y,b.x-a.x), head = Math.max(5,width*3);
  ctx.strokeStyle=color;ctx.fillStyle=color;ctx.lineWidth=width;
  ctx.beginPath();ctx.moveTo(a.x,a.y);ctx.lineTo(b.x,b.y);ctx.stroke();
  ctx.beginPath();ctx.moveTo(b.x,b.y);ctx.lineTo(b.x-head*Math.cos(angle-Math.PI/6),b.y-head*Math.sin(angle-Math.PI/6));ctx.lineTo(b.x-head*Math.cos(angle+Math.PI/6),b.y-head*Math.sin(angle+Math.PI/6));ctx.closePath();ctx.fill();
}
function paint(canvas: HTMLCanvasElement, frame: MechanicsFrame, selectedId: string | null) {
  const ctx=canvas.getContext("2d");if(!ctx)return;
  const w=canvas.width,h=canvas.height,xy=(p:{x:number;y:number})=>({x:p.x*w,y:p.y*h});
  ctx.clearRect(0,0,w,h);ctx.fillStyle="#FFFFFF";ctx.fillRect(0,0,w,h);
  // Render only relationships supplied by the attention/adaptive matrices.
  const byName=new Map(frame.vectors.map(v=>[v.name,v]));
  for(const wire of frame.wires){
    const a=byName.get(wire.from),b=byName.get(wire.to);if(!a||!b)continue;
    const active=selectedId!=null&&(wire.from===selectedId||wire.to===selectedId);
    ctx.globalAlpha=selectedId==null?.34:active?.9:.07;
    const p=xy(a.origin),q=xy(b.origin),dx=q.x-p.x,dy=q.y-p.y;
    const bend=Math.max(18,Math.min(90,Math.abs(dx)*.35+Math.abs(dy)*.08));
    const side=(wire.from.localeCompare(wire.to)<=0?1:-1);
    const control={x:(p.x+q.x)/2+side*bend,y:(p.y+q.y)/2};
    ctx.strokeStyle=wire.weight>=0?"#2563EB":"#94A3B8";ctx.lineWidth=1+Math.min(2,Math.abs(wire.weight)*2);
    ctx.beginPath();ctx.moveTo(p.x,p.y);ctx.quadraticCurveTo(control.x,control.y,q.x,q.y);ctx.stroke();
    const t=.88,tx=(1-t)*(1-t)*p.x+2*(1-t)*t*control.x+t*t*q.x,ty=(1-t)*(1-t)*p.y+2*(1-t)*t*control.y+t*t*q.y;
    const angle=Math.atan2(q.y-control.y,q.x-control.x),head=7;
    ctx.fillStyle=ctx.strokeStyle;ctx.beginPath();ctx.moveTo(q.x,q.y);ctx.lineTo(q.x-head*Math.cos(angle-.48),q.y-head*Math.sin(angle-.48));ctx.lineTo(q.x-head*Math.cos(angle+.48),q.y-head*Math.sin(angle+.48));ctx.closePath();ctx.fill();
    if(active||selectedId==null){ctx.font="10px 'DM Sans',sans-serif";ctx.textAlign="center";ctx.fillStyle=wire.weight>=0?"#2563EB":"#64748B";ctx.fillText(wire.weight.toFixed(2),tx,ty-5);}
  }
  ctx.globalAlpha=1;const cellW=w;
  for(const v of frame.vectors){const active=selectedId===v.name,muted=selectedId!=null&&!active,o=xy(v.origin),e=xy(v.end);
    ctx.globalAlpha = muted ? .22 : 1;ctx.beginPath();ctx.arc(o.x,o.y,active?7:4.5,0,Math.PI*2);ctx.fillStyle="#1D4ED8";ctx.fill();
    if(v.direction!=null&&v.magnitude!=null)arrow(ctx,o,e,active?"#1D4ED8":"#2563EB",v.weight==null?1.3:1.1+Math.min(1,Math.abs(v.weight))*4);
    const labelSize=Math.max(9,15-frame.vectors.length*.15);ctx.font=active?"600 "+(labelSize+3)+"px 'DM Sans',sans-serif":"500 "+labelSize+"px 'DM Sans',sans-serif";ctx.textAlign="center";ctx.textBaseline="top";ctx.fillStyle=active?"#1D4ED8":"#7B8494";
    ctx.fillText(v.name.replaceAll("_"," "),o.x,o.y+11,Math.max(48,cellW-8));
  }ctx.globalAlpha=1;
}
function Details({decision,vector,frame,onDismiss}:{decision:QoinVectorDecision|null;vector:MechanicsVector|null;frame:MechanicsFrame;onDismiss:()=>void}){
  const touch=useRef<number|null>(null),trace=decision?.feature_trace?.find(x=>x.name===vector?.name);
  const interactions=vector?frame.wires.filter(w=>w.from===vector.name||w.to===vector.name).sort((a,b)=>Math.abs(b.weight)-Math.abs(a.weight)):[];
  const strategy=decision?.strategy_parameters as {bullish_weights?:Record<string,number>;bearish_weights?:Record<string,number>;feature_scales?:Record<string,number>}|undefined;
  const gates=decision?.diagnostics?Object.entries(decision.diagnostics).filter(([,v])=>typeof v==="boolean"):[];
  const limits=decision?.diagnostics?Object.entries(decision.diagnostics).filter(([k,v])=>typeof v==="number"&&/threshold|limit/i.test(k)):[];
  const composition=decision?.adaptive_v2?.composition;
  return <div className="qoin-mechanics-backdrop" onClick={onDismiss} role="presentation"><section className="qoin-mechanics-sheet" role="dialog" aria-modal="true" aria-label={vector?.name??"Decision details"} onClick={e=>e.stopPropagation()} onTouchStart={e=>{touch.current=e.touches[0]?.clientY??null;}} onTouchEnd={e=>{const y=e.changedTouches[0]?.clientY;if(touch.current!=null&&y!=null&&y-touch.current>70)onDismiss();touch.current=null;}}>
    <div className="qoin-mechanics-sheet-handle"/>
    {vector?<><h2>{vector.name.replaceAll("_"," ")}</h2><div className="qoin-mechanics-detail-grid">
      <span>Raw value <b>{fmt(vector.rawValue)}</b></span><span>Normalized <b>{fmt(vector.normalizedValue)}</b></span><span>Scale <b>{fmt(vector.scale)}</b></span><span>Clamped <b>{fmt(vector.clampedValue)}</b></span><span>Direction <b>{fmt(vector.direction,4)} rad</b></span><span>Magnitude <b>{fmt(vector.magnitude)}</b></span><span>Weight <b>{fmt(vector.weight)}</b></span><span>Spacing <b>{fmt(vector.spacing)}</b></span>
    </div><h3>Interactions</h3>{interactions.length?interactions.map(w=><div className="qoin-mechanics-detail-row" key={w.from+":"+w.to}><span>{w.from} → {w.to}</span><b>{fmt(w.weight)}</b></div>):<p>No reported interactions for this variable.</p>}{trace?<p className="qoin-mechanics-detail-note">{trace.transform}</p>:null}</>
    :<><h2>Decision</h2><div className="qoin-mechanics-detail-grid"><span>State <b>{decision?.decision??decision?.action?.toUpperCase()??"—"}</b></span><span>Signed score <b>{fmt(decision?.score)}</b></span><span>Alignment <b>{fmt(decision?.alignment)}</b></span><span>Angle <b>{fmt(decision?.angle_radians)} rad</b></span><span>Magnitude <b>{fmt(decision?.magnitude)}</b></span></div>
      <h3>Contributions</h3>{(decision?.feature_trace??[]).map(x=><div className="qoin-mechanics-detail-row" key={x.name}><span>{x.name.replaceAll("_"," ")}</span><b>B {fmt(x.bullish_weighted_term,4)} · S {fmt(x.bearish_weighted_term,4)}</b></div>)}
      <h3>Strategy weights</h3>{(decision?.feature_trace??[]).map(x=>{const b=strategy?.bullish_weights?.[x.name],s=strategy?.bearish_weights?.[x.name],scale=strategy?.feature_scales?.[x.name];return b==null&&s==null&&scale==null?null:<div className="qoin-mechanics-detail-row" key={x.name}><span>{x.name.replaceAll("_"," ")}</span><b>{b==null?"—":fmt(b,4)} / {s==null?"—":fmt(s,4)} / {scale==null?"—":fmt(scale,4)}</b></div>;})}
      <h3>Gate diagnostics</h3>{gates.map(([k,v])=><div className="qoin-mechanics-detail-row" key={k}><span>{k.replaceAll("_"," ")}</span><b>{v?"Yes":"No"}</b></div>)}{limits.map(([k,v])=><div className="qoin-mechanics-detail-row" key={k}><span>{k.replaceAll("_"," ")}</span><b>{fmt(v as number)}</b></div>)}
      {composition&&Object.values(composition).some(v=>v!=null)?<><h3>Live / learned composition</h3>{Object.entries(composition).filter(([,v])=>v!=null).map(([k,v])=><div className="qoin-mechanics-detail-row" key={k}><span>{k.replaceAll("_"," ")}</span><b>{typeof v==="boolean"?String(v):typeof v==="number"?fmt(v):String(v)}</b></div>)}</>:null}
    </>}
  </section></div>;
}
export default function MechanicsScreen({decision,marketState,streamStatus,symbol,instrumentId,market,name,onBack}:Props){
  const canvas=useRef<HTMLCanvasElement>(null),motion=useRef(createMechanicsMotionState()),raf=useRef<number|null>(null);
  const [selection,setSelection]=useState<MechanicsSelection>(createMechanicsSelection),[reducedMotion,setReducedMotion]=useState(false),[chartExpanded,setChartExpanded]=useState(false),[toolsOpen,setToolsOpen]=useState(false),[settingsOpen,setSettingsOpen]=useState(false),[explanationOpen,setExplanationOpen]=useState(false);
  const frame=useMemo(()=>buildMechanicsFrame(decision),[decision]),stale=streamStatus!=="connected";
  const selected=selection.selectedId?frame.vectors.find(v=>v.name===selection.selectedId)??null:null;
  useEffect(()=>{const el=canvas.current;if(!el)return;if(raf.current!=null)cancelAnimationFrame(raf.current);
    const now=performance.now();
    if(stale){const seeded=motion.current.to?motion.current:updateMechanicsMotion(motion.current,frame,now,0);motion.current=markMechanicsStale(seeded,now);paint(el,getMechanicsMotionFrame(motion.current,now),selection.selectedId);return;}
    motion.current=resumeMechanicsMotion(motion.current);motion.current=updateMechanicsMotion(motion.current,frame,now,reducedMotion?0:undefined);
    const draw=()=>{const t=performance.now();paint(el,getMechanicsMotionFrame(motion.current,t),selection.selectedId);if(mechanicsMotionIsActive(motion.current,t))raf.current=requestAnimationFrame(draw);else raf.current=null;};
    draw();return()=>{if(raf.current!=null)cancelAnimationFrame(raf.current);};
  },[frame,stale,selection.selectedId,reducedMotion]);
  useEffect(()=>{const query=window.matchMedia("(prefers-reduced-motion: reduce)");const change=()=>setReducedMotion(query.matches);change();query.addEventListener("change",change);return()=>query.removeEventListener("change",change);},[]);
  useEffect(()=>{const el=canvas.current;if(!el)return;const resize=()=>paint(el,getMechanicsMotionFrame(motion.current,performance.now()),selection.selectedId);window.addEventListener("resize",resize);return()=>window.removeEventListener("resize",resize);},[selection.selectedId]);
  const selectAt=(event:MouseEvent<HTMLCanvasElement>)=>{const r=event.currentTarget.getBoundingClientRect(),x=(event.clientX-r.left)/r.width,y=(event.clientY-r.top)/r.height;
    const name=findMechanicsVectorAtPoint(frame,{x,y});
    if(name)setSelection(s=>selectMechanicsVector(s,name));
  };
  const score=decision?.score,threshold=decision?.diagnostics?.signal_threshold??decision?.diagnostics?.threshold;
  const distance=score==null||threshold==null?null:threshold-Math.abs(score),tight=distance==null||threshold==null||threshold<=0?0:1-Math.min(1,Math.abs(distance)/threshold);
  return <main className="qoin-mechanics-screen" aria-label="Instrument mechanics">
    <div className="qoin-mechanics-topbar">
      <button type="button" className="qoin-mechanics-back" onClick={onBack} aria-label="Back to instruments">←</button>
      <div className="qoin-mechanics-chart-toolbar">
      <span>MARKET PRICE</span>
      <button type="button" aria-expanded={chartExpanded} onClick={()=>setChartExpanded(value=>!value)}>{chartExpanded ? "Collapse chart" : "Expand chart"}</button>
      <div className="qoin-mechanics-tools">
        <button type="button" className="qoin-mechanics-tools-trigger" aria-haspopup="menu" aria-expanded={toolsOpen} onClick={()=>setToolsOpen(value=>!value)}>⋯ <span>Menu</span></button>
        {toolsOpen?<div className="qoin-mechanics-tools-menu" role="menu">
          <button type="button" role="menuitem" onClick={()=>{setSettingsOpen(true);setToolsOpen(false);}}>Settings</button>
          <button type="button" role="menuitem" onClick={()=>{setExplanationOpen(true);setToolsOpen(false);}}>Explanation</button>
        </div>:null}
      </div>
      </div>
    </div>
    <div className="qoin-mechanics-desktop-columns">
      <section className="qoin-mechanics-market-column" aria-label="Market workspace">
    <div className={`qoin-mechanics-chart-wrap ${chartExpanded ? "is-expanded" : "is-compact"}`}><TradingChart symbol={symbol} market={market} name={name} /></div>
    <section className="qoin-live-data-panel" aria-label="Live provider market data">
      <div className="qoin-live-data-heading"><strong>Live market inputs · {marketState?.venue || "No source yet"}</strong><span>{marketState?.event_count ? String(marketState.event_count.toLocaleString()) + " events" : "Waiting for source events"}</span></div>
      <div className="qoin-live-data-grid">
        <span>Last price <b>{fmt(marketState?.last_price,8)}</b></span>
        <span>Best bid / ask <b>{fmt(marketState?.best_bid,8)} / {fmt(marketState?.best_ask,8)}</b></span>
        <span>Spread (bps) <b>{fmt(marketState?.spread_bps,3)}</b></span>
        <span>Bid depth · top 20 <b>{fmt(marketState?.bid_depth_size,4)}</b></span>
        <span>Ask depth · top 20 <b>{fmt(marketState?.ask_depth_size,4)}</b></span>
        <span>Depth imbalance <b>{fmt(marketState?.liquidity_imbalance,4)}</b></span>
        <span>Base volume (rolling) <b>{fmt(marketState?.total_trade_size,4)}</b></span>
        <span>Quote volume (rolling) <b>{fmt(marketState?.total_trade_quote_volume,2)}</b></span>
        <span>Signed quote flow <b>{fmt(marketState?.signed_quote_flow,2)}</b></span>
        <span>Trade count <b>{marketState?.trade_count?.toLocaleString() ?? "—"}</b></span>
        <span>Funding <b>{fmt(marketState?.funding_rate,6)}</b></span>
        <span>Open interest <b>{fmt(marketState?.open_interest,4)}</b></span>
        <span>Liquidation pressure <b>{fmt(marketState?.liquidation_pressure,4)}</b></span>
      </div>
      
    </section>
    <canvas ref={canvas} className="qoin-mechanics-canvas" width={1440} height={900} role="img" tabIndex={0} aria-label="Engine variable vector space. Select a vector to inspect its values and interactions." onClick={selectAt} onKeyDown={e=>{if(e.key==="Enter"&&frame.vectors.length)setSelection(s=>selectMechanicsVector(s,frame.vectors[0].name));}}/>
    <button type="button" className="qoin-mechanics-decision-strip" style={{gap:14-tight*7,padding:14-tight*4}} onClick={()=>setSelection(selectMechanicsDecision())}>
      <span className="qoin-mechanics-decision-state">{decision?.decision??decision?.action?.toUpperCase()??"—"}</span>
      <span>Score <b>{fmt(score)}</b></span><span>Threshold distance <b>{fmt(distance)}</b></span><span>Alignment <b>{fmt(decision?.alignment)}</b></span><span>Angle <b>{fmt(decision?.angle_radians)} rad</b></span><span>Magnitude <b>{fmt(decision?.magnitude)}</b></span>{stale?<small>STALE</small>:null}
    </button>
    <LiveTradingPanel symbol={instrumentId || symbol} name={name} />
      </section>
      <aside className="qoin-mechanics-chat-column" aria-label="Chats">
        <DemoMechanicsChats />
      </aside>
    </div>
    {selection.modalOpen?<Details decision={decision} vector={selected} frame={frame} onDismiss={()=>setSelection(dismissMechanicsSelection())}/>:null}
    {settingsOpen?<div className="qoin-mechanics-backdrop" onClick={()=>setSettingsOpen(false)} role="presentation"><section className="qoin-mechanics-sheet qoin-mechanics-info-sheet" role="dialog" aria-modal="true" aria-label="Mechanics settings" onClick={e=>e.stopPropagation()}><div className="qoin-mechanics-sheet-handle"/><button type="button" className="qoin-mechanics-sheet-close" onClick={()=>setSettingsOpen(false)} aria-label="Close settings">×</button><h2>Settings</h2><p>Control how the mechanics workspace is displayed.</p><label className="qoin-mechanics-setting-row"><span><strong>Reduce motion</strong><small>Use a still vector layout instead of animated transitions.</small></span><input type="checkbox" checked={reducedMotion} onChange={e=>setReducedMotion(e.target.checked)}/></label><label className="qoin-mechanics-setting-row"><span><strong>Expanded market chart</strong><small>Give the market chart more vertical space.</small></span><input type="checkbox" checked={chartExpanded} onChange={e=>setChartExpanded(e.target.checked)}/></label></section></div>:null}
    {explanationOpen?<div className="qoin-mechanics-backdrop" onClick={()=>setExplanationOpen(false)} role="presentation"><section className="qoin-mechanics-sheet qoin-mechanics-info-sheet qoin-mechanics-explanation-sheet" role="dialog" aria-modal="true" aria-label="Mechanics explanation" onClick={e=>e.stopPropagation()}><div className="qoin-mechanics-sheet-handle"/><button type="button" className="qoin-mechanics-sheet-close" onClick={()=>setExplanationOpen(false)} aria-label="Close explanation">×</button><h2>How Qoin mechanics work</h2><p className="qoin-mechanics-info-intro">This workspace exposes the inputs, relationships and decision produced by the selected instrument's active Qoin engine.</p><article><h3>Market inputs</h3><p>Live inputs are measurements received from the connected market-data provider. Price, spread, order-book depth, volume, flow, funding and open interest are shown only when the provider supplies them. Missing values are not fabricated.</p></article><article><h3>Vector space</h3><p>Each plotted vector represents an engine feature. Its direction and magnitude describe its current normalized contribution; selecting a vector opens its raw value, normalized value, scale, weight and reported interactions.</p></article><article><h3>Connections and weights</h3><p>Lines represent relationships reported by the engine's attention or adaptive matrices. The signed weight indicates the relationship's direction and strength. Selecting a vector highlights its connected relationships.</p></article><article><h3>Decision strip</h3><p>The decision, signed score, threshold distance, alignment, angle and magnitude summarize the engine output. They are engine values, not a probability or a guarantee of future performance.</p></article><article><h3>Chats and live trading</h3><p>Chats provide the conversation workspace for the selected instrument. Live trading controls are separate from the mechanics explanation and remain subject to account, broker, funding and risk checks.</p></article></section></div>:null}
  </main>;
}
