import { DEMO_ARCHIVE, DEMO_EXPLORE, DEMO_MECHANICS_CHATS, DEMO_PROFILE, DEMO_CONTENT_NOTICE, type QoinDemoInstrument } from "@qoin/core";

function DemoInstrumentGrid({ title, items }: { title: string; items: QoinDemoInstrument[] }) {
  return <section className="demo-content-section" aria-label={title}>
    <div className="demo-content-heading"><div><span className="demo-eyebrow">SAMPLE DATASET</span><h2>{title}</h2><p>Structured instrument examples for exploring the workspace layout.</p></div><span className="demo-count">{items.length} INSTRUMENTS</span></div>
    <div className="demo-instrument-grid">
      {items.map((item, index) => <article className="demo-instrument-card" key={item.id}>
        <div className="demo-instrument-top"><span className="demo-instrument-index">{String(index + 1).padStart(2, "0")}</span><span className="demo-pill">{item.assetClass.toUpperCase()}</span></div>
        <div className="demo-instrument-name"><strong>{item.symbol}</strong><span>{item.name}</span></div>
        <p>{item.thesis}</p>
        <div className="demo-instrument-meta"><span>{item.venue}</span><span>{item.quote}</span></div>
        <div className="demo-instrument-foot"><span>{item.category}</span><span className={"demo-risk demo-risk-" + item.risk.toLowerCase()}>{item.risk} risk</span></div>
        <small>{item.horizon} · Demo preview</small>
      </article>)}
    </div>
  </section>;
}

export function DemoArchiveCollection() {
  return <DemoInstrumentGrid title="Sample archive" items={DEMO_ARCHIVE} />;
}

export function DemoExploreCollection() {
  return <DemoInstrumentGrid title="Explore examples" items={DEMO_EXPLORE} />;
}

export function DemoMechanicsChats() {
  return <section className="demo-content-section demo-mechanics-chats" aria-label="Sample mechanics conversations">
    <div className="demo-content-heading"><div><span className="demo-eyebrow">MECHANICS LIBRARY</span><h2>Research conversations</h2><p>Twenty worked examples showing how to ask questions about Qoin's calculations, data quality and research process.</p></div><span className="demo-count">{DEMO_MECHANICS_CHATS.length} CONVERSATIONS</span></div>
    <div className="demo-chat-list">
      {DEMO_MECHANICS_CHATS.map((chat, index) => <details className="demo-chat-item" key={chat.id}>
        <summary><span className="demo-chat-number">{String(index + 1).padStart(2, "0")}</span><span className="demo-chat-summary"><strong>{chat.title}</strong><small>{chat.topic} · {chat.updated}</small></span><span className="demo-chat-open">+</span></summary>
        <div className="demo-chat-body">
          <div className="demo-chat-message demo-chat-user"><span>RESEARCH QUESTION</span><p>{chat.prompt}</p></div>
          <div className="demo-chat-message demo-chat-assistant"><span>QOIN EXPLANATION · SAMPLE</span><p>{chat.response}</p></div>
          <div className="demo-chat-followup"><strong>Suggested next check</strong><p>{chat.followUp}</p></div>
          <small className="demo-chat-method">{chat.method}</small>
        </div>
      </details>)}
    </div>
    <p className="demo-content-notice">{DEMO_CONTENT_NOTICE}</p>
  </section>;
}

export function DemoProfileSummary() {
  return <section className="demo-profile-section">
    <div className="demo-profile-top"><div className="demo-profile-avatar">AM</div><div><span className="demo-eyebrow">DEMO PROFILE</span><h2>{DEMO_PROFILE.name}</h2><p>{DEMO_PROFILE.handle} · {DEMO_PROFILE.joined}</p></div></div>
    <p className="demo-profile-bio">{DEMO_PROFILE.bio}</p>
    <div className="demo-profile-stats">{DEMO_PROFILE.stats.map((item) => <div key={item.label}><strong>{item.value}</strong><span>{item.label}</span></div>)}</div>
    <div className="demo-profile-columns"><div><strong>Research interests</strong><div className="demo-interest-list">{DEMO_PROFILE.interests.map((item) => <span key={item}>{item}</span>)}</div></div><div><strong>Recent sample activity</strong>{DEMO_PROFILE.activity.map((item) => <div className="demo-activity" key={item.title}><span>{item.time}</span><b>{item.title}</b><small>{item.detail}</small></div>)}</div></div>
    <p className="demo-content-notice">{DEMO_CONTENT_NOTICE} This profile is not connected to a real user account.</p>
  </section>;
}
