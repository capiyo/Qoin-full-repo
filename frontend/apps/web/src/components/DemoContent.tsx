import { useState } from "react";
import { DEMO_ARCHIVE, DEMO_EXPLORE, DEMO_EXPLORE_NEWS, DEMO_MECHANICS_CHATS, DEMO_PROFILE, type DemoExploreNews, type QoinDemoInstrument, type QoinNewsItem } from "@qoin/core";

function DemoInstrumentGrid({ items }: { items: QoinDemoInstrument[] }) {
  return <div className="demo-instrument-grid">
    {items.map((item) => <article className="demo-instrument-card" key={item.id}>
      <div className="demo-instrument-name"><strong>{item.symbol}</strong><span>{item.name}</span></div>
      <p>{item.thesis}</p>
    </article>)}
  </div>;
}


export function ArchiveMarketNews({ news, status }: { news: QoinNewsItem[]; status: string }) {
  const [channel, setChannel] = useState<"USD" | "EUR">("USD");
  const [opened, setOpened] = useState<QoinNewsItem | null>(null);
  const terms: Record<"USD" | "EUR", string[]> = {
    USD: ["usd", "dollar", "dxy", "federal reserve", "fed", "treasury", "us rates", "united states"],
    EUR: ["eur", "euro", "european central bank", "ecb", "eurozone", "euro area", "frankfurt"],
  };
  const matches = news.filter((item) => {
    const haystack = [item.headline, item.summary, item.related, item.category].filter(Boolean).join(" ").toLowerCase();
    return terms[channel].some((term) => haystack.includes(term));
  });
  const visible = matches;
  return <section className="archive-market-news" aria-label="Currency market news">
    <div className="archive-news-heading"><div><span className="archive-news-eyebrow">MARKET CHANNELS</span><h2>Latest market news</h2><p>Switch currency channels to follow the latest provider-reported developments.</p></div><span className={"archive-news-status " + (status === "connected" ? "is-live" : "")}>{status === "connected" ? "PROVIDER CONNECTED" : status.toUpperCase()}</span></div>
    <div className="archive-news-channels" role="tablist" aria-label="Currency news channels">
      {(["USD", "EUR"] as const).map((code) => <button key={code} type="button" role="tab" aria-selected={channel === code} className={channel === code ? "active" : ""} onClick={() => setChannel(code)}><strong>{code}</strong><span>{code === "USD" ? "US dollar" : "Euro"}</span></button>)}
    </div>
    {visible.length ? <div className="archive-news-list">{visible.slice(0, 8).map((item) => <button type="button" className="archive-news-item" key={String(item.id)} onClick={() => setOpened(item)}>
      <span className="archive-news-item-meta"><span>{item.source || "Market source"}</span><time>{item.published_at_ms ? new Date(item.published_at_ms).toLocaleString() : "Time unavailable"}</time></span>
      <strong>{item.headline}</strong><span className="archive-news-summary">{item.summary || "Open the full provider commentary for details."}</span><span className="archive-news-open">Open full commentary ↗</span>
    </button>)}</div> : <div className="archive-news-empty">{status === "loading" ? "Loading the latest currency-market news…" : "No provider headlines tagged for this currency are available yet. Qoin will not relabel unrelated stories as currency-specific news."}</div>}
    {opened ? <div className="archive-commentary-backdrop" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setOpened(null); }}><article className="archive-commentary" role="dialog" aria-modal="true" aria-label="Full market commentary">
      <header><div><span className="archive-news-eyebrow">{channel} MARKET COMMENTARY</span><span className="archive-commentary-source">{opened.source} · {opened.published_at_ms ? new Date(opened.published_at_ms).toLocaleString() : "Publication time unavailable"}</span></div><button type="button" aria-label="Close commentary" onClick={() => setOpened(null)}>×</button></header>
      <h2>{opened.headline}</h2><p className="archive-commentary-body">{opened.summary || "The provider did not supply an expanded summary for this headline."}</p>
      <div className="archive-commentary-note">This view shows the complete commentary summary returned by the news provider. Use the source link for the full original article. It is not a Qoin-generated forecast or trading signal.</div>
      {opened.url ? <a className="archive-commentary-source-link" href={opened.url} target="_blank" rel="noreferrer">Read original report ↗</a> : null}
    </article></div> : null}
  </section>;
}

export function DemoArchiveCollection() {
  return <DemoInstrumentGrid items={DEMO_ARCHIVE} />;
}

export function DemoExploreCollection({ social, news, liveEquities = [], onLike, onComments }: {
  social: Record<string, { liked: boolean; comments: Array<{ id: string; author: string; body: string; createdAt: number }> }>;
  news?: DemoExploreNews[];
  liveEquities?: QoinDemoInstrument[];
  onLike: (id: string) => void;
  onComments: (id: string, symbol: string, name: string) => void;
}) {
  const [category, setCategory] = useState("All");
  const [search, setSearch] = useState("");
  const categories = ["All", "Technology", "Semiconductors", "Financials", "Healthcare", "Energy", "Consumer & Retail", "Communication Services", "Industrials", "Other equities"];
  const knownSymbols = new Set(DEMO_EXPLORE.map((item) => item.symbol.toUpperCase()));
  const allEquities = [...DEMO_EXPLORE, ...liveEquities.filter((item) => !knownSymbols.has(item.symbol.toUpperCase()))];
  const equities = allEquities.filter((item) => (category === "All" || item.category === category) && (search === "" || `${item.name} ${item.symbol} ${item.category}`.toLowerCase().includes(search.toLowerCase())));
  const headlines = news?.length ? news : DEMO_EXPLORE_NEWS;
  return <div className="explore-discovery">
    <section className="explore-discovery-heading">
      <div><p className="eyebrow">MARKET DISCOVERY</p><h2>Explore stocks &amp; markets</h2><p>Discover listed companies, follow market themes and catch up on equity-market news.</p></div>
      <label className="explore-market-search"><span aria-hidden="true">⌕</span><input value={search} onChange={(event) => setSearch(event.target.value)} placeholder="Search companies or tickers…" aria-label="Search companies or tickers"/></label>
    </section>
    <div className="explore-category-tabs" role="tablist" aria-label="Stock market sectors">
      {categories.map((item) => <button type="button" role="tab" aria-selected={category === item} className={category === item ? "active" : ""} key={item} onClick={() => setCategory(item)}>{item}</button>)}
    </div>
    <section className="explore-market-section">
      <div className="explore-section-heading"><div><h3>Listed companies</h3><p>{equities.length} companies · Live quotes appear only when supplied by a connected market-data provider</p></div><span className="explore-demo-label">SAMPLE DIRECTORY</span></div>
      {equities.length ? <div className="explore-commodity-grid">{equities.map((item) => {
        const state = social[item.id] || { liked: false, comments: [] };
        return <article className="explore-commodity-card" key={item.id}>
          <div className="explore-commodity-top"><span className="explore-commodity-mark">{item.symbol.slice(0,1)}</span><span className="explore-commodity-category">{item.category}</span></div>
          <div className="explore-commodity-name"><strong>{item.name}</strong><span>{item.symbol}</span></div>
          <p>{item.thesis}</p>
          <div className="explore-commodity-market-data"><strong>—</strong><span>Live quote unavailable</span></div>
          <div className="explore-social-actions">
            <button type="button" className={state.liked ? "liked" : ""} aria-pressed={state.liked} onClick={() => onLike(item.id)}>♥ <span>{state.liked ? "Liked" : "Like"}</span></button>
            <button type="button" onClick={() => onComments(item.id,item.symbol,item.name)}>Comments <span className="qoin-social-count">{state.comments.length}</span></button>
          </div>
        </article>;
      })}</div> : <p className="provider-empty">No listed companies match that search.</p>}
    </section>
    <section className="explore-news-section">
      <div className="explore-section-heading"><div><p className="eyebrow">MARKET UPDATES</p><h3>Stock-market news</h3><p>Provider headlines when available; otherwise clearly labelled illustrative briefs.</p></div><span className="explore-news-count">{headlines.length} stories</span></div>
      <div className="explore-news-grid">{headlines.map((item) => {
        const state = social[item.id] || { liked: false, comments: [] };
        return <article className="explore-news-card" key={item.id}>
          <div className="explore-news-meta"><span>{item.source}</span><time>{item.publishedAt}</time></div>
          <span className="explore-news-category">{item.category}</span>
          <h4>{item.headline}</h4><p>{item.summary}</p>
          {item.related && <small className="explore-news-related">Related stocks · {item.related}</small>}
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
