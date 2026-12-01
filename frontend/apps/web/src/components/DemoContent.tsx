import { useState } from "react";
import { DEMO_ARCHIVE, DEMO_EXPLORE, DEMO_EXPLORE_NEWS, DEMO_MECHANICS_CHATS, DEMO_PROFILE, type DemoExploreNews, type QoinDemoInstrument } from "@qoin/core";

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

export function DemoExploreCollection({ social, news, liveCommodities = [], onLike, onComments }: {
  social: Record<string, { liked: boolean; comments: Array<{ id: string; author: string; body: string; createdAt: number }> }>;
  news?: DemoExploreNews[];
  liveCommodities?: QoinDemoInstrument[];
  onLike: (id: string) => void;
  onComments: (id: string, symbol: string, name: string) => void;
}) {
  const [category, setCategory] = useState("All");
  const [search, setSearch] = useState("");
  const categories = ["All", "Energy", "Precious metals", "Industrial metals", "Agriculture", "Soft commodities", "Battery materials", "Energy materials", "Forest products", "Other commodities"];
  const knownSymbols = new Set(DEMO_EXPLORE.map((item) => item.symbol.toUpperCase()));
  const allCommodities = [...DEMO_EXPLORE, ...liveCommodities.filter((item) => !knownSymbols.has(item.symbol.toUpperCase()))];
  const commodities = allCommodities.filter((item) => (category === "All" || item.category === category) && (search === "" || `${item.name} ${item.symbol} ${item.category}`.toLowerCase().includes(search.toLowerCase())));
  const headlines = news?.length ? news : DEMO_EXPLORE_NEWS;
  return <div className="explore-discovery">
    <section className="explore-discovery-heading">
      <div><p className="eyebrow">MARKET DISCOVERY</p><h2>Explore commodities</h2><p>Browse markets beyond your Archive. Market prices appear only when a connected provider supplies them.</p></div>
      <label className="explore-market-search"><span aria-hidden="true">⌕</span><input value={search} onChange={(event) => setSearch(event.target.value)} placeholder="Search commodities…" aria-label="Search commodities"/></label>
    </section>
    <div className="explore-category-tabs" role="tablist" aria-label="Commodity categories">
      {categories.map((item) => <button type="button" role="tab" aria-selected={category === item} className={category === item ? "active" : ""} key={item} onClick={() => setCategory(item)}>{item}</button>)}
    </div>
    <section className="explore-market-section">
      <div className="explore-section-heading"><div><h3>Commodity markets</h3><p>{commodities.length} markets · Sample directory until live instrument coverage is connected</p></div><span className="explore-demo-label">DEMO DIRECTORY</span></div>
      {commodities.length ? <div className="explore-commodity-grid">{commodities.map((item) => {
        const state = social[item.id] || { liked: false, comments: [] };
        return <article className="explore-commodity-card" key={item.id}>
          <div className="explore-commodity-top"><span className="explore-commodity-mark">{item.name.slice(0,1)}</span><span className="explore-commodity-category">{item.category}</span></div>
          <div className="explore-commodity-name"><strong>{item.name}</strong><span>{item.symbol}</span></div>
          <p>{item.thesis}</p>
          <div className="explore-commodity-market-data"><strong>—</strong><span>Live quote unavailable</span></div>
          <div className="explore-social-actions">
            <button type="button" className={state.liked ? "liked" : ""} aria-pressed={state.liked} onClick={() => onLike(item.id)}>♥ <span>{state.liked ? "Liked" : "Like"}</span></button>
            <button type="button" onClick={() => onComments(item.id,item.symbol,item.name)}>Comments <span className="qoin-social-count">{state.comments.length}</span></button>
          </div>
        </article>;
      })}</div> : <p className="provider-empty">No commodities match that search.</p>}
    </section>
    <section className="explore-news-section">
      <div className="explore-section-heading"><div><p className="eyebrow">MARKET UPDATES</p><h3>Commodities news</h3><p>Provider headlines when available; otherwise clearly labelled sample briefs.</p></div><span className="explore-news-count">{headlines.length} stories</span></div>
      <div className="explore-news-grid">{headlines.map((item) => {
        const state = social[item.id] || { liked: false, comments: [] };
        return <article className="explore-news-card" key={item.id}>
          <div className="explore-news-meta"><span>{item.source}</span><time>{item.publishedAt}</time></div>
          <span className="explore-news-category">{item.category}</span>
          <h4>{item.headline}</h4><p>{item.summary}</p>
          {item.related && <small className="explore-news-related">Related markets · {item.related}</small>}
          {item.url ? <a className="explore-news-read" href={item.url} target="_blank" rel="noreferrer">Read source ↗</a> : null}
          <div className="explore-social-actions">
            <button type="button" className={state.liked ? "liked" : ""} aria-pressed={state.liked} onClick={() => onLike(item.id)}>♥ <span>{state.liked ? "Liked" : "Like"}</span></button>
            <button type="button" onClick={() => onComments(item.id,item.category,item.headline)}>Comments <span className="qoin-social-count">{state.comments.length}</span></button>
          </div>
        </article>;
      })}</div>
    </section>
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
