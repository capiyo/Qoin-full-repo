import { DEMO_ARCHIVE, DEMO_EXPLORE, DEMO_MECHANICS_CHATS, DEMO_PROFILE, type QoinDemoInstrument } from "@qoin/core";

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

export function DemoExploreCollection({ social, onLike, onComments }: {
  social: Record<string, { liked: boolean; comments: Array<{ id: string; author: string; body: string; createdAt: number }> }>;
  onLike: (id: string) => void;
  onComments: (id: string, symbol: string, name: string) => void;
}) {
  return <div className="demo-instrument-grid">
    {DEMO_EXPLORE.map((item) => {
      const state = social[item.id] || { liked: false, comments: [] };
      return <article className="demo-instrument-card" key={item.id}>
        <div className="demo-instrument-name"><strong>{item.symbol}</strong><span>{item.name}</span></div>
        <p>{item.thesis}</p>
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
