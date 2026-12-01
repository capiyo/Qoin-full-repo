import { useState } from "react";
import { DEMO_ARCHIVE, DEMO_EXPLORE, DEMO_MECHANICS_CHATS, DEMO_PROFILE, type QoinAlgorithmCatalogue, type QoinDemoInstrument } from "@qoin/core";

function DemoInstrumentGrid({ items }: { items: QoinDemoInstrument[] }) {
  return <div className="demo-instrument-grid">
    {items.map((item) => <article className="demo-instrument-card" key={item.id}>
      <div className="demo-instrument-name"><strong>{item.symbol}</strong><span>{item.name}</span></div>
      <p>{item.thesis}</p>
    </article>)}
  </div>;
}

export function DemoArchiveCollection() {
  return <DemoInstrumentGrid items={DEMO_ARCHIVE} />;
}

export function DemoExploreCollection({ social, algorithms, onLike, onComments, onOpenInstrument, onSelectMode, onSelectAlgorithm }: {
  social: Record<string, { liked: boolean; comments: Array<{ id: string; author: string; body: string; createdAt: number }> }>;
  algorithms: QoinAlgorithmCatalogue["algorithms"];
  onLike: (id: string) => void;
  onComments: (id: string, symbol: string, name: string) => void;
  onOpenInstrument: (symbol: string) => void;
  onSelectMode: (symbol: string, mode: "live" | "backtest") => void;
  onSelectAlgorithm: (symbol: string, algorithmId: string) => void;
}) {
  const [modes, setModes] = useState<Record<string, "live" | "backtest">>({});
  const [algorithmIds, setAlgorithmIds] = useState<Record<string, string>>({});
  const availableAlgorithms = algorithms.filter((item) => item.status === "active" && (item.algorithm_id === "qoin-vector-baseline" || item.algorithm_id === "qoin-measure-ledger-v2"));
  return <div className="demo-instrument-grid demo-explore-grid">
    {DEMO_EXPLORE.map((item) => {
      const state = social[item.id] || { liked: false, comments: [] };
      const mode = modes[item.id] || "live";
      const algorithmId = algorithmIds[item.id] || "qoin-vector-baseline";
      const riskWidth = item.risk === "Elevated" ? 82 : item.risk === "Moderate" ? 58 : 34;
      const horizonWidth = item.horizon === "Intraday" ? 36 : item.horizon === "Swing" ? 62 : 88;
      const focus = [
        { label: "Liquidity", value: item.assetClass === "fx" ? 78 : item.assetClass === "crypto" ? 72 : 58 },
        { label: "Volatility", value: riskWidth },
        { label: "Macro cycle", value: item.assetClass === "commodity" || item.assetClass === "index" ? 78 : 54 },
        { label: "Time horizon", value: horizonWidth },
      ];
      return <article className="demo-instrument-card demo-explore-card" key={item.id}>
        <div className="demo-explore-card-heading">
          <button type="button" className="demo-explore-identity" onClick={() => onOpenInstrument(item.symbol)} aria-label={`Open ${item.name} research`}>
            <span className="demo-explore-symbol">{item.symbol.slice(0, 1)}</span>
            <span><strong>{item.symbol}</strong><small>{item.name}</small></span>
          </button>
          <span className={`demo-risk-pill risk-${item.risk.toLowerCase()}`}>{item.risk} risk</span>
        </div>
        <div className="demo-explore-classification"><span>{item.category}</span><span>{item.horizon}</span><span>{item.quote} quote</span></div>
        <p className="demo-explore-thesis">{item.thesis}</p>
        <section className="demo-explore-profile" aria-label="Illustrative research profile">
          <div className="demo-explore-profile-heading"><strong>Research profile</strong><span>ILLUSTRATIVE DEMO</span></div>
          {focus.map((factor) => <div className="demo-explore-factor" key={factor.label}><span>{factor.label}</span><div><i style={{ width: `${factor.value}%` }} /></div></div>)}
        </section>
        <div className="demo-explore-controls">
          <label className="demo-explore-algorithm"><span>Algorithm</span><select aria-label={`${item.name} algorithm`} value={algorithmId} onChange={(event) => { setAlgorithmIds((current) => ({ ...current, [item.id]: event.target.value })); onSelectAlgorithm(item.symbol, event.target.value); }}>
            <option value="qoin-vector-baseline">V1 · Vector</option>
            <option value="qoin-measure-ledger-v2">V2 · Measure + Ledger</option>
            {availableAlgorithms.filter((algorithm) => algorithm.algorithm_id !== "qoin-vector-baseline" && algorithm.algorithm_id !== "qoin-measure-ledger-v2").map((algorithm) => <option key={algorithm.algorithm_id} value={algorithm.algorithm_id}>{algorithm.display_name}</option>)}
          </select></label>
          <div className="demo-explore-mode" role="group" aria-label={`${item.name} research mode`}>
            <button type="button" className={mode === "live" ? "active" : ""} aria-pressed={mode === "live"} onClick={() => { setModes((current) => ({ ...current, [item.id]: "live" })); onSelectMode(item.symbol, "live"); }}>Live</button>
            <button type="button" className={mode === "backtest" ? "active" : ""} aria-pressed={mode === "backtest"} onClick={() => { setModes((current) => ({ ...current, [item.id]: "backtest" })); onSelectMode(item.symbol, "backtest"); }}>Backtest</button>
          </div>
        </div>
        <div className="qoin-explore-social demo-explore-social">
          <button type="button" className={state.liked ? "liked" : ""} aria-pressed={state.liked} onClick={() => onLike(item.id)}>♥ {state.liked ? "Liked" : "Like"}</button>
          <button type="button" onClick={() => onComments(item.id, item.symbol, item.name)}>Comments <span className="qoin-social-count">{state.comments.length}</span></button>
        </div>
      </article>;
    })}
  </div>;
}

export function DemoMechanicsChats() {
  return <section className="demo-mechanics-chats">
    <div className="demo-chat-list">
      {DEMO_MECHANICS_CHATS.map((chat) => <details className="demo-chat-item" key={chat.id}>
        <summary><span className="demo-chat-summary"><strong>{chat.title}</strong></span><span className="demo-chat-open">+</span></summary>
        <div className="demo-chat-body">
          <div className="demo-chat-message demo-chat-user"><p>{chat.prompt}</p></div>
          <div className="demo-chat-message demo-chat-assistant"><p>{chat.response}</p></div>
          <div className="demo-chat-followup"><p>{chat.followUp}</p></div>
        </div>
      </details>)}
    </div>
  </section>;
}

export function DemoProfileSummary() {
  return <section className="demo-profile-section">
    <div className="demo-profile-top"><div className="demo-profile-avatar">AM</div><div><h2>{DEMO_PROFILE.name}</h2></div></div>
    <p className="demo-profile-bio">{DEMO_PROFILE.bio}</p>
    <div className="demo-profile-columns">
      <div><div className="demo-interest-list">{DEMO_PROFILE.interests.map((item) => <span key={item}>{item}</span>)}</div></div>
      <div>{DEMO_PROFILE.activity.map((item) => <div className="demo-activity" key={item.title}><b>{item.title}</b><small>{item.detail}</small></div>)}</div>
    </div>
  </section>;
}
