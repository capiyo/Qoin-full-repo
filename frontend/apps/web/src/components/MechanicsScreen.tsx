import { useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import {
  buildMechanicsFrame, createMechanicsMotionState, createMechanicsSelection, findMechanicsVectorAtPoint,
  dismissMechanicsSelection, getMechanicsMotionFrame, markMechanicsStale,
  resumeMechanicsMotion, selectMechanicsDecision, selectMechanicsVector,
  updateMechanicsMotion, mechanicsMotionIsActive, type MechanicsFrame, type MechanicsSelection, type MechanicsVector,
} from "@qoin/core";
import type { QoinVectorDecision, QoinMarketState } from "@qoin/core";
import TradingChart from "./TradingChart";
import LiveTradingPanel from "./LiveTradingPanel";

type Props = { decision: QoinVectorDecision | null; marketState?: QoinMarketState | null; streamStatus: string; symbol: string; instrumentId?: string; market: string; name: string; onBack: () => void; };
const fmt = (value: number | null | undefined, digits = 5) => value == null || !Number.isFinite(value) ? "—" : value.toFixed(digits);

const BLUE = "47,107,255", ROSE = "255,77,109", SLATE = "120,132,158", INK = "#0B1220";
const FONT = "'Inter','SF Pro Display','Segoe UI',system-ui,sans-serif";

function arrow(ctx: CanvasRenderingContext2D, a: {x:number;y:number}, b: {x:number;y:number}, color: string, width: number) {
  const angle = Math.atan2(b.y-a.y,b.x-a.x), head = Math.max(8,width*3.4);
  ctx.strokeStyle=color;ctx.fillStyle=color;ctx.lineWidth=width;ctx.lineCap="round";
  ctx.beginPath();ctx.moveTo(a.x,a.y);ctx.lineTo(b.x-Math.cos(angle)*head*.6,b.y-Math.sin(angle)*head*.6);ctx.stroke();
  ctx.beginPath();ctx.moveTo(b.x,b.y);ctx.lineTo(b.x-head*Math.cos(angle-Math.PI/7),b.y-head*Math.sin(angle-Math.PI/7));ctx.lineTo(b.x-head*Math.cos(angle+Math.PI/7),b.y-head*Math.sin(angle+Math.PI/7));ctx.closePath();ctx.fill();
}
function paint(canvas: HTMLCanvasElement, frame: MechanicsFrame, selectedId: string | null, stale: boolean) {
  const ctx=canvas.getContext("2d");if(!ctx)return;
  const w=canvas.clientWidth,h=canvas.clientHeight;if(!w||!h)return;
  const dpr=canvas.width/w;ctx.setTransform(dpr,0,0,dpr,0,0);
  const xy=(p:{x:number;y:number})=>({x:p.x*w,y:p.y*h});
  ctx.clearRect(0,0,w,h);ctx.fillStyle="#FFFFFF";ctx.fillRect(0,0,w,h);
  const glow=ctx.createRadialGradient(w*.5,h*.39,0,w*.5,h*.39,Math.max(w,h)*.55);
  glow.addColorStop(0,"rgba("+BLUE+",.07)");glow.addColorStop(1,"rgba("+BLUE+",0)");ctx.fillStyle=glow;ctx.fillRect(0,0,w,h);
  ctx.globalAlpha=stale?.55:1;
  const byName=new Map(frame.vectors.map(v=>[v.name,v]));
  const maxWire=Math.max(.0001,...frame.wires.map(x=>Math.abs(x.weight)));
  for(const wire of frame.wires){
    const a=byName.get(wire.from),b=byName.get(wire.to);if(!a||!b)continue;
    const active=selectedId!=null&&(wire.from===selectedId||wire.to===selectedId);
    const strength=Math.min(1,Math.abs(wire.weight)/maxWire);
    const rgb=wire.weight>=0?BLUE:SLATE;
    const p=xy(a.origin),q=xy(b.origin),dx=q.x-p.x,dy=q.y-p.y;
    const bend=Math.max(20,Math.min(120,Math.hypot(dx,dy)*.22));
    const side=(wire.from.localeCompare(wire.to)<=0?1:-1),len=Math.hypot(dx,dy)||1;
    const control={x:(p.x+q.x)/2-dy/len*bend*side,y:(p.y+q.y)/2+dx/len*bend*side};
    const alpha=selectedId==null?.08+.34*strength:active?.55+.4*strength:.025;
    const g=ctx.createLinearGradient(p.x,p.y,q.x,q.y);g.addColorStop(0,"rgba("+rgb+","+(alpha*.35)+")");g.addColorStop(1,"rgba("+rgb+","+alpha+")");
    ctx.strokeStyle=g;ctx.lineWidth=(active?2.6:1.2)+strength*(active?2.4:1.6);ctx.lineCap="round";
    ctx.beginPath();ctx.moveTo(p.x,p.y);ctx.quadraticCurveTo(control.x,control.y,q.x,q.y);ctx.stroke();
    if(active){const t=.5,tx=(1-t)*(1-t)*p.x+2*(1-t)*t*control.x+t*t*q.x,ty=(1-t)*(1-t)*p.y+2*(1-t)*t*control.y+t*t*q.y;
      ctx.font="600 12px "+FONT;ctx.textAlign="center";ctx.textBaseline="middle";const text=wire.weight.toFixed(2),tw=ctx.measureText(text).width+16;
      ctx.fillStyle="#FFFFFF";ctx.beginPath();ctx.roundRect(tx-tw/2,ty-11,tw,22,11);ctx.fill();ctx.fillStyle="rgb("+rgb+")";ctx.fillText(text,tx,ty+.5);}
  }
  const count=frame.vectors.length,labelSize=Math.max(12,Math.min(17,18-count*.18));
  for(const v of frame.vectors){
    const active=selectedId===v.name,muted=selectedId!=null&&!active,o=xy(v.origin),e=xy(v.end);
    const rgb=v.normalizedValue==null?SLATE:v.normalizedValue>=0?BLUE:ROSE;
    ctx.globalAlpha=(stale?.55:1)*(muted?.28:1);
    const mag=v.magnitude==null?0:Math.min(1,v.magnitude);
    const halo=ctx.createRadialGradient(o.x,o.y,0,o.x,o.y,18+mag*26+(active?10:0));halo.addColorStop(0,"rgba("+rgb+",.28)");halo.addColorStop(1,"rgba("+rgb+",0)");
    ctx.fillStyle=halo;ctx.beginPath();ctx.arc(o.x,o.y,18+mag*26+(active?10:0),0,Math.PI*2);ctx.fill();
    if(v.direction!=null&&v.magnitude!=null)arrow(ctx,o,e,"rgb("+rgb+")",v.weight==null?2.4:2+Math.min(1,Math.abs(v.weight))*3.2);
    ctx.beginPath();ctx.arc(o.x,o.y,active?10:7.5,0,Math.PI*2);ctx.fillStyle="#FFFFFF";ctx.fill();
    ctx.beginPath();ctx.arc(o.x,o.y,active?7:4.8,0,Math.PI*2);ctx.fillStyle="rgb("+rgb+")";ctx.fill();
    const below=e.y<=o.y;const label=v.name.replaceAll("_"," ");
    ctx.font=(active?"700 ":"600 ")+(labelSize+(active?1:0))+"px "+FONT;ctx.textAlign="center";ctx.textBaseline="middle";
    const ly=o.y+(below?24:-24),maxW=Math.max(96,w*.42),tw=Math.min(maxW,ctx.measureText(label).width),lx=Math.min(w-tw/2-10,Math.max(tw/2+10,o.x));ctx.lineJoin="round";ctx.lineWidth=5;ctx.strokeStyle="rgba(255,255,255,.96)";ctx.strokeText(label,lx,ly,maxW);
    ctx.fillStyle=active?"rgb("+rgb+")":INK;ctx.fillText(label,lx,ly,maxW);
  }
  ctx.globalAlpha=1;
}
function Details({decision,vector,frame,onDismiss}:{decision:QoinVectorDecision|null;vector:MechanicsVector|null;frame:MechanicsFrame;onDismiss:()=>void}){
  const touch=useRef<number|null>(null),trace=decision?.feature_trace?.find(x=>x.name===vector?.name);
  const interactions=vector?frame.wires.filter(w=>w.from===vector.name||w.to===vector.name).sort((a,b)=>Math.abs(b.weight)-Math.abs(a.weight)):[];
  const strategy=decision?.strategy_parameters as {bullish_weights?:Record<string,number>;bearish_weights?:Record<string,number>;feature_scales?:Record<string,number>}|undefined;
  const gates=decision?.diagnostics?Object.entries(decision.diagnostics).filter(([,v])=>typeof v==="boolean"):[];
  const limits=decision?.diagnostics?Object.entries(decision.diagnostics).filter(([k,v])=>typeof v==="number"&&/threshold|limit/i.test(k)):[];
  const composition=decision?.adaptive_v2?.composition;
  return <div className="qm-backdrop" onClick={onDismiss} role="presentation"><section className="qm-sheet" role="dialog" aria-modal="true" aria-label={vector?.name??"Decision details"} onClick={e=>e.stopPropagation()} onTouchStart={e=>{touch.current=e.touches[0]?.clientY??null;}} onTouchEnd={e=>{const y=e.changedTouches[0]?.clientY;if(touch.current!=null&&y!=null&&y-touch.current>70)onDismiss();touch.current=null;}}>
    <div className="qm-handle"/>
    {vector?<><h2>{vector.name.replaceAll("_"," ")}</h2><div className="qm-detail-grid">
      <span>Raw value <b>{fmt(vector.rawValue)}</b></span><span>Normalized <b>{fmt(vector.normalizedValue)}</b></span><span>Scale <b>{fmt(vector.scale)}</b></span><span>Clamped <b>{fmt(vector.clampedValue)}</b></span><span>Direction <b>{fmt(vector.direction,4)} rad</b></span><span>Magnitude <b>{fmt(vector.magnitude)}</b></span><span>Weight <b>{fmt(vector.weight)}</b></span><span>Spacing <b>{fmt(vector.spacing)}</b></span>
    </div><h3>Interactions</h3>{interactions.length?interactions.map(w=><div className="qm-detail-row" key={w.from+":"+w.to}><span>{w.from} → {w.to}</span><b>{fmt(w.weight)}</b></div>):<p>No reported interactions for this variable.</p>}{trace?<p className="qoin-mechanics-detail-note">{trace.transform}</p>:null}</>
    :<><h2>Decision</h2><div className="qm-detail-grid"><span>State <b>{decision?.decision??decision?.action?.toUpperCase()??"—"}</b></span><span>Signed score <b>{fmt(decision?.score)}</b></span><span>Alignment <b>{fmt(decision?.alignment)}</b></span><span>Angle <b>{fmt(decision?.angle_radians)} rad</b></span><span>Magnitude <b>{fmt(decision?.magnitude)}</b></span></div>
      <h3>Contributions</h3>{(decision?.feature_trace??[]).map(x=><div className="qm-detail-row" key={x.name}><span>{x.name.replaceAll("_"," ")}</span><b>B {fmt(x.bullish_weighted_term,4)} · S {fmt(x.bearish_weighted_term,4)}</b></div>)}
      <h3>Strategy weights</h3>{(decision?.feature_trace??[]).map(x=>{const b=strategy?.bullish_weights?.[x.name],s=strategy?.bearish_weights?.[x.name],scale=strategy?.feature_scales?.[x.name];return b==null&&s==null&&scale==null?null:<div className="qm-detail-row" key={x.name}><span>{x.name.replaceAll("_"," ")}</span><b>{b==null?"—":fmt(b,4)} / {s==null?"—":fmt(s,4)} / {scale==null?"—":fmt(scale,4)}</b></div>;})}
      <h3>Gate diagnostics</h3>{gates.map(([k,v])=><div className="qm-detail-row" key={k}><span>{k.replaceAll("_"," ")}</span><b>{v?"Yes":"No"}</b></div>)}{limits.map(([k,v])=><div className="qm-detail-row" key={k}><span>{k.replaceAll("_"," ")}</span><b>{fmt(v as number)}</b></div>)}
      {composition&&Object.values(composition).some(v=>v!=null)?<><h3>Live / learned composition</h3>{Object.entries(composition).filter(([,v])=>v!=null).map(([k,v])=><div className="qm-detail-row" key={k}><span>{k.replaceAll("_"," ")}</span><b>{typeof v==="boolean"?String(v):typeof v==="number"?fmt(v):String(v)}</b></div>)}</>:null}
    </>}
  </section></div>;
}
export default function MechanicsScreen({decision,marketState,streamStatus,symbol,instrumentId,market,name,onBack}:Props){
  const canvas=useRef<HTMLCanvasElement>(null),motion=useRef(createMechanicsMotionState()),raf=useRef<number|null>(null);
  const [selection,setSelection]=useState<MechanicsSelection>(createMechanicsSelection),[reducedMotion,setReducedMotion]=useState(false),[marketOpen,setMarketOpen]=useState(false),[settingsOpen,setSettingsOpen]=useState(false);
  const frame=useMemo(()=>buildMechanicsFrame(decision),[decision]),stale=streamStatus!=="connected";
  const selected=selection.selectedId?frame.vectors.find(v=>v.name===selection.selectedId)??null:null;
  const redraw=()=>{const el=canvas.current;if(el)paint(el,getMechanicsMotionFrame(motion.current,performance.now()),selection.selectedId,stale);};
  useEffect(()=>{const el=canvas.current;if(!el)return;if(raf.current!=null)cancelAnimationFrame(raf.current);
    const now=performance.now();
    if(stale){const seeded=motion.current.to?motion.current:updateMechanicsMotion(motion.current,frame,now,0);motion.current=markMechanicsStale(seeded,now);paint(el,getMechanicsMotionFrame(motion.current,now),selection.selectedId,true);return;}
    motion.current=resumeMechanicsMotion(motion.current);motion.current=updateMechanicsMotion(motion.current,frame,now,reducedMotion?0:undefined);
    const draw=()=>{const t=performance.now();paint(el,getMechanicsMotionFrame(motion.current,t),selection.selectedId,false);if(mechanicsMotionIsActive(motion.current,t))raf.current=requestAnimationFrame(draw);else raf.current=null;};
    draw();return()=>{if(raf.current!=null)cancelAnimationFrame(raf.current);};
  },[frame,stale,selection.selectedId,reducedMotion]);
  useEffect(()=>{const query=window.matchMedia("(prefers-reduced-motion: reduce)");const change=()=>setReducedMotion(query.matches);change();query.addEventListener("change",change);return()=>query.removeEventListener("change",change);},[]);
  useEffect(()=>{const el=canvas.current;if(!el)return;
    const resize=()=>{const dpr=Math.min(2,window.devicePixelRatio||1),w=el.clientWidth,h=el.clientHeight;if(!w||!h)return;el.width=Math.round(w*dpr);el.height=Math.round(h*dpr);redraw();};
    resize();const observer=new ResizeObserver(resize);observer.observe(el);return()=>observer.disconnect();
  // eslint-disable-next-line react-hooks/exhaustive-deps
  },[selection.selectedId,stale]);
  const selectAt=(event:MouseEvent<HTMLCanvasElement>)=>{const r=event.currentTarget.getBoundingClientRect(),x=(event.clientX-r.left)/r.width,y=(event.clientY-r.top)/r.height;
    const hit=findMechanicsVectorAtPoint(frame,{x,y});
    if(hit)setSelection(s=>selectMechanicsVector(s,hit));
  };
  const score=decision?.score,threshold=decision?.diagnostics?.signal_threshold??decision?.diagnostics?.threshold;
  const distance=score==null||threshold==null?null:threshold-Math.abs(score);
  const state=String(decision?.decision??decision?.action?.toUpperCase()??"—");
  return <main className="qm-screen" aria-label="Instrument mechanics">
    <canvas ref={canvas} className="qm-canvas" role="img" tabIndex={0} aria-label="Engine variable vector space. Select a vector to inspect its values and interactions." onClick={selectAt} onKeyDown={e=>{if(e.key==="Enter"&&frame.vectors.length)setSelection(s=>selectMechanicsVector(s,frame.vectors[0].name));}}/>
    <header className="qm-bar">
      <button type="button" className="qm-round" onClick={onBack} aria-label="Back to instruments">←</button>
      <div className="qm-title"><strong>{name}</strong><span>{symbol}</span></div>
      <div className="qm-bar-actions">
        <button type="button" className="qm-pill" onClick={()=>setMarketOpen(true)}>Market</button>
        <button type="button" className="qm-round" onClick={()=>setSettingsOpen(true)} aria-label="Settings">⋯</button>
      </div>
    </header>
    <button type="button" className="qm-decision" data-state={state} onClick={()=>setSelection(selectMechanicsDecision())}>
      <span className="qm-decision-state">{state}</span>
      <span className="qm-metrics"><span>Score <b>{fmt(score,3)}</b></span><span>To threshold <b>{fmt(distance,3)}</b></span><span>Alignment <b>{fmt(decision?.alignment,3)}</b></span><span>Angle <b>{fmt(decision?.angle_radians,3)}</b></span><span>Magnitude <b>{fmt(decision?.magnitude,3)}</b></span></span>
      {stale?<small className="qm-stale">Reconnecting</small>:null}
    </button>
    {selection.modalOpen?<Details decision={decision} vector={selected} frame={frame} onDismiss={()=>setSelection(dismissMechanicsSelection())}/>:null}
    {marketOpen?<div className="qm-backdrop" onClick={()=>setMarketOpen(false)} role="presentation"><section className="qm-sheet qm-market-sheet" role="dialog" aria-modal="true" aria-label="Market" onClick={e=>e.stopPropagation()}>
      <div className="qm-handle"/><div className="qm-sheet-head"><h2>Market</h2><button type="button" className="qm-round" onClick={()=>setMarketOpen(false)} aria-label="Close market">×</button></div>
      <div className="qm-chart"><TradingChart symbol={symbol} market={market} name={name} /></div>
      <h3>Live market inputs</h3>
      <div className="qm-live-grid">
        <span>Last price <b>{fmt(marketState?.last_price,2)}</b></span>
        <span>Best bid <b>{fmt(marketState?.best_bid,2)}</b></span>
        <span>Best ask <b>{fmt(marketState?.best_ask,2)}</b></span>
        <span>Spread (bps) <b>{fmt(marketState?.spread_bps,3)}</b></span>
        <span>Bid depth <b>{fmt(marketState?.bid_depth_size,4)}</b></span>
        <span>Ask depth <b>{fmt(marketState?.ask_depth_size,4)}</b></span>
        <span>Depth imbalance <b>{fmt(marketState?.liquidity_imbalance,4)}</b></span>
        <span>Base volume <b>{fmt(marketState?.total_trade_size,4)}</b></span>
        <span>Quote volume <b>{fmt(marketState?.total_trade_quote_volume,2)}</b></span>
        <span>Signed quote flow <b>{fmt(marketState?.signed_quote_flow,2)}</b></span>
        <span>Trade count <b>{marketState?.trade_count?.toLocaleString() ?? "—"}</b></span>
        <span>Funding <b>{fmt(marketState?.funding_rate,6)}</b></span>
        <span>Open interest <b>{fmt(marketState?.open_interest,4)}</b></span>
        <span>Liquidation pressure <b>{fmt(marketState?.liquidation_pressure,4)}</b></span>
      </div>
      <LiveTradingPanel symbol={instrumentId || symbol} name={name} />
    </section></div>:null}
    {settingsOpen?<div className="qm-backdrop" onClick={()=>setSettingsOpen(false)} role="presentation"><section className="qm-sheet" role="dialog" aria-modal="true" aria-label="Mechanics settings" onClick={e=>e.stopPropagation()}>
      <div className="qm-handle"/><div className="qm-sheet-head"><h2>Settings</h2><button type="button" className="qm-round" onClick={()=>setSettingsOpen(false)} aria-label="Close settings">×</button></div>
      <label className="qm-setting"><strong>Reduce motion</strong><input type="checkbox" checked={reducedMotion} onChange={e=>setReducedMotion(e.target.checked)}/></label>
    </section></div>:null}
  </main>;
}
