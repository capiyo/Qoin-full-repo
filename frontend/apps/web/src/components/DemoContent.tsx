import { DEMO_ARCHIVE, DEMO_CONTENT_NOTICE, DEMO_EXPLORE, DEMO_MECHANICS_CHATS, DEMO_PROFILE } from "@qoin/core";

function DemoInstrumentCollection({ title, items, onOpen }: { title: string; items: typeof DEMO_ARCHIVE; onOpen: (item: typeof DEMO_ARCHIVE[number]) => void }) {
  return <section className="qoin-demo-collection" aria-label={title}>
    <header><div><p className="eyebrow">SAMPLE DATA · 20 INSTRUMENTS</p><h2>{title}</h2></div><span>DEMO ONLY</span></header>
    <p className="qoin-demo-notice">{DEMO_CONTENT_NOTICE}</p>
    <div className="qoin-demo-instrument-grid">{items.map((item) => <article className="qoin-demo-instrument" key={item.id} role="button" tabIndex={0} aria-label={`Open ${item.name} mechanics`} onClick={() => onOpen(item)} onKeyDown={(event) => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); onOpen(item); } }}>
      <div className="qoin-demo-instrument-top"><span>{item.assetClass.toUpperCase()}</span><small>{item.risk} risk</small></div>
      <h3>{item.name}</h3><strong>{item.symbol}</strong>
      <p>{item.thesis}</p>
      <footer><span>{item.venue}</span><span>{item.horizon}</span></footer>
    </article>)}</div>
  </section>;
}

export function DemoArchiveCollection({ onOpen }: { onOpen: (item: typeof DEMO_ARCHIVE[number]) => void }) {
  return <DemoInstrumentCollection title="Archive sample collection" items={DEMO_ARCHIVE} onOpen={onOpen} />;
}

export function DemoExploreCollection({ onOpen }: { onOpen: (item: typeof DEMO_EXPLORE[number]) => void }) {
  return <DemoInstrumentCollection title="Explore sample collection" items={DEMO_EXPLORE} onOpen={onOpen} />;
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
    <p className="qoin-demo-profile-label">SAMPLE PROFILE · DEMO ONLY · NOT YOUR ACCOUNT ACTIVITY</p>
    <div className="demo-profile-top"><div className="demo-profile-avatar">AM</div><div><h2>{DEMO_PROFILE.name}</h2></div></div>
    <p className="demo-profile-bio">{DEMO_PROFILE.bio}</p>
    <div className="demo-profile-columns">
      <div><div className="demo-interest-list">{DEMO_PROFILE.interests.map((item) => <span key={item}>{item}</span>)}</div></div>
      <div>{DEMO_PROFILE.activity.map((item) => <div className="demo-activity" key={item.title}><b>{item.title}</b><small>{item.detail}</small></div>)}</div>
    </div>
  </section>;
}
