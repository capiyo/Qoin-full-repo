import { DEMO_ARCHIVE, DEMO_EXPLORE, DEMO_MECHANICS_CHATS, DEMO_PROFILE } from "@qoin/core";

function DemoInstrumentCollection({ title, items, onOpen }: { title: string; items: typeof DEMO_ARCHIVE; onOpen: (item: typeof DEMO_ARCHIVE[number]) => void }) {
  return <section className="qoin-demo-collection" aria-label={title}>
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

const GUEST_PROFILE_CHANNELS = [
  { name: "Arsenal Matchday", category: "Football", members: 2840, points: 1240, description: "Match previews, line-ups and post-match discussions." },
  { name: "Premier League Hub", category: "Football", members: 1960, points: 860, description: "League news, fixtures and weekly predictions." },
  { name: "Football Analytics", category: "Analysis", members: 740, points: 520, description: "Statistics, tactical breakdowns and fan analysis." },
] as const;

const GUEST_PROFILE_LEADERS = [
  { name: "Maya K.", handle: "@maya_gunner", points: 2840 },
  { name: "Alex T.", handle: "@northbank", points: 2310 },
  { name: "Sam O.", handle: "@sam_stats", points: 1980 },
  { name: "John Doe", handle: "@guest_fan", points: 1240 },
  { name: "David M.", handle: "@david_afc", points: 990 },
] as const;

export function DemoProfileSummary() {
  return <section className="demo-profile-section" aria-label="Guest profile sample content">
    <p className="qoin-demo-profile-label">GUEST PROFILE PREVIEW · SAMPLE DATA ONLY</p>
    <div className="demo-profile-summary">
      <strong>Fan overview</strong>
      <p className="demo-profile-bio">{DEMO_PROFILE.bio}</p>
    </div>
    <div className="demo-profile-stats" aria-label="Sample profile statistics">
      {DEMO_PROFILE.stats.map((item) => <div className="demo-profile-stat" key={item.label}><span>{item.label}</span><strong>{item.value}</strong></div>)}
      <div className="demo-profile-stat"><span>Community points</span><strong>1,240</strong></div>
      <div className="demo-profile-stat"><span>Channels joined</span><strong>3</strong></div>
      <div className="demo-profile-stat"><span>Membership</span><strong>{DEMO_PROFILE.joined}</strong></div>
    </div>
    <section className="demo-profile-subsection" aria-label="Your channels">
      <div className="demo-profile-section-heading"><strong>Your channels</strong><small>3 sample channels</small></div>
      <div className="demo-profile-channel-list">
        {GUEST_PROFILE_CHANNELS.map((channel) => <article className="demo-profile-channel" key={channel.name}>
          <div className="demo-profile-channel-top"><strong>{channel.name}</strong><span>{channel.category}</span></div>
          <p>{channel.description}</p>
          <div className="demo-profile-channel-meta"><span>{channel.members.toLocaleString()} members</span><strong>{channel.points.toLocaleString()} pts</strong></div>
        </article>)}
      </div>
    </section>
    <section className="demo-profile-subsection" aria-label="Community leaderboard">
      <div className="demo-profile-section-heading"><strong>Arsenal community leaderboard</strong><small>Sample rankings</small></div>
      <div className="demo-profile-leaderboard">
        {GUEST_PROFILE_LEADERS.map((member, index) => <div className={member.handle === "@guest_fan" ? "demo-profile-leader is-current" : "demo-profile-leader"} key={member.handle}>
          <span className="demo-profile-rank">{index + 1}</span>
          <span className="demo-profile-leader-person"><strong>{member.name}</strong><small>{member.handle}</small></span>
          <strong className="demo-profile-leader-points">{member.points.toLocaleString()} pts</strong>
        </div>)}
      </div>
    </section>
    <div className="demo-profile-interests"><strong>Interests</strong><p>{DEMO_PROFILE.interests.join(" · ")}</p></div>
    <p className="demo-content-notice">All statistics, channel memberships and leaderboard entries above are local demonstration data. They are not connected to an account, wallet, live community or trading service.</p>
  </section>;
}
