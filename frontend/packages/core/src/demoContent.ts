export type QoinDemoInstrument = {
  id: string;
  symbol: string;
  name: string;
  assetClass: "crypto" | "equity" | "commodity" | "fx" | "index";
  venue: string;
  quote: string;
  category: string;
  thesis: string;
  risk: "Lower" | "Moderate" | "Elevated";
  horizon: "Intraday" | "Swing" | "Long-term";
};

export const DEMO_PROFILE = {
  name: "Alex Morgan",
  handle: "@alex.research",
  joined: "Member since 2024",
  bio: "Independent market researcher exploring systematic strategies across digital and traditional markets.",
  stats: [
    { label: "Saved instruments", value: "20" },
    { label: "Research sessions", value: "34" },
    { label: "Notes created", value: "86" },
  ],
  interests: ["Market structure", "Vector models", "Risk measurement", "Macro cycles"],
  activity: [
    { title: "Reviewed BTC market structure", detail: "Order-flow and liquidity research · Sample activity", time: "Today" },
    { title: "Compared two volatility regimes", detail: "Cross-market study · Sample activity", time: "Yesterday" },
    { title: "Saved a rates watchlist", detail: "Macro research · Sample activity", time: "2 days ago" },
  ],
};

export const DEMO_ARCHIVE: QoinDemoInstrument[] = [
  { id:"archive-btc", symbol:"BTC/USD", name:"Bitcoin", assetClass:"crypto", venue:"Demo Digital Markets", quote:"USD", category:"Digital asset", thesis:"Large-cap market structure and spot-perpetual basis.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-eth", symbol:"ETH/USD", name:"Ethereum", assetClass:"crypto", venue:"Demo Digital Markets", quote:"USD", category:"Digital asset", thesis:"Network activity, liquidity depth and derivatives positioning.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-sol", symbol:"SOL/USD", name:"Solana", assetClass:"crypto", venue:"Demo Digital Markets", quote:"USD", category:"Digital asset", thesis:"High-velocity ecosystem with changing liquidity conditions.", risk:"Elevated", horizon:"Intraday" },
  { id:"archive-bnb", symbol:"BNB/USD", name:"BNB", assetClass:"crypto", venue:"Demo Digital Markets", quote:"USD", category:"Digital asset", thesis:"Exchange-linked token structure and relative strength.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-xrp", symbol:"XRP/USD", name:"XRP", assetClass:"crypto", venue:"Demo Digital Markets", quote:"USD", category:"Digital asset", thesis:"Cross-venue liquidity and event sensitivity.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-ada", symbol:"ADA/USD", name:"Cardano", assetClass:"crypto", venue:"Demo Digital Markets", quote:"USD", category:"Digital asset", thesis:"Liquidity participation and multi-session momentum.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-avax", symbol:"AVAX/USD", name:"Avalanche", assetClass:"crypto", venue:"Demo Digital Markets", quote:"USD", category:"Digital asset", thesis:"Volatility clustering and ecosystem rotation.", risk:"Elevated", horizon:"Intraday" },
  { id:"archive-link", symbol:"LINK/USD", name:"Chainlink", assetClass:"crypto", venue:"Demo Digital Markets", quote:"USD", category:"Digital asset", thesis:"Relative strength and derivatives positioning.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-dot", symbol:"DOT/USD", name:"Polkadot", assetClass:"crypto", venue:"Demo Digital Markets", quote:"USD", category:"Digital asset", thesis:"Range structure and participation breadth.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-doge", symbol:"DOGE/USD", name:"Dogecoin", assetClass:"crypto", venue:"Demo Digital Markets", quote:"USD", category:"Digital asset", thesis:"Sentiment-sensitive flow and liquidity gaps.", risk:"Elevated", horizon:"Intraday" },
  { id:"archive-gold", symbol:"XAU/USD", name:"Gold", assetClass:"commodity", venue:"Demo Macro Markets", quote:"USD", category:"Precious metal", thesis:"Real-yield sensitivity and defensive allocation research.", risk:"Moderate", horizon:"Long-term" },
  { id:"archive-silver", symbol:"XAG/USD", name:"Silver", assetClass:"commodity", venue:"Demo Macro Markets", quote:"USD", category:"Precious metal", thesis:"Industrial demand, precious-metal beta and volatility.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-oil", symbol:"WTI/USD", name:"WTI Crude", assetClass:"commodity", venue:"Demo Macro Markets", quote:"USD", category:"Energy", thesis:"Inventory events, term structure and supply risk.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-brent", symbol:"BRENT/USD", name:"Brent Crude", assetClass:"commodity", venue:"Demo Macro Markets", quote:"USD", category:"Energy", thesis:"Global supply balance and regional energy premiums.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-eurusd", symbol:"EUR/USD", name:"Euro / US Dollar", assetClass:"fx", venue:"Demo FX Markets", quote:"USD", category:"Major FX", thesis:"Rate differentials and macro-event sensitivity.", risk:"Moderate", horizon:"Swing" },
  { id:"archive-gbpusd", symbol:"GBP/USD", name:"Pound / US Dollar", assetClass:"fx", venue:"Demo FX Markets", quote:"USD", category:"Major FX", thesis:"UK-US rate repricing and session liquidity.", risk:"Elevated", horizon:"Intraday" },
  { id:"archive-usdjpy", symbol:"USD/JPY", name:"US Dollar / Yen", assetClass:"fx", venue:"Demo FX Markets", quote:"JPY", category:"Major FX", thesis:"Yield spread, intervention risk and carry dynamics.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-spx", symbol:"SPX", name:"S&P 500", assetClass:"index", venue:"Demo Index Markets", quote:"USD", category:"Equity index", thesis:"Breadth, volatility regime and macro positioning.", risk:"Moderate", horizon:"Long-term" },
  { id:"archive-ndx", symbol:"NDX", name:"Nasdaq 100", assetClass:"index", venue:"Demo Index Markets", quote:"USD", category:"Equity index", thesis:"Growth duration, concentration and volatility.", risk:"Elevated", horizon:"Swing" },
  { id:"archive-dax", symbol:"DAX", name:"DAX 40", assetClass:"index", venue:"Demo Index Markets", quote:"EUR", category:"Equity index", thesis:"European cyclicals, exports and broad risk appetite.", risk:"Moderate", horizon:"Swing" },
];

export const DEMO_EXPLORE: QoinDemoInstrument[] = [
  { id:"explore-msft", symbol:"MSFT", name:"Microsoft", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Technology equity", thesis:"Cloud growth, operating margins and index concentration.", risk:"Moderate", horizon:"Long-term" },
  { id:"explore-aapl", symbol:"AAPL", name:"Apple", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Technology equity", thesis:"Hardware cycles, services mix and consumer demand.", risk:"Moderate", horizon:"Long-term" },
  { id:"explore-nvda", symbol:"NVDA", name:"NVIDIA", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Semiconductors", thesis:"AI infrastructure demand and semiconductor cycle exposure.", risk:"Elevated", horizon:"Swing" },
  { id:"explore-amzn", symbol:"AMZN", name:"Amazon", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Consumer / cloud", thesis:"Cloud margins, retail efficiency and capex intensity.", risk:"Moderate", horizon:"Long-term" },
  { id:"explore-googl", symbol:"GOOGL", name:"Alphabet", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Technology equity", thesis:"Advertising demand, cloud growth and AI competition.", risk:"Moderate", horizon:"Long-term" },
  { id:"explore-meta", symbol:"META", name:"Meta Platforms", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Technology equity", thesis:"Ad pricing, engagement and investment discipline.", risk:"Elevated", horizon:"Swing" },
  { id:"explore-tsla", symbol:"TSLA", name:"Tesla", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Automotive", thesis:"Delivery cycles, margins and high dispersion of outcomes.", risk:"Elevated", horizon:"Swing" },
  { id:"explore-jpm", symbol:"JPM", name:"JPMorgan Chase", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Financials", thesis:"Net interest income, credit quality and capital strength.", risk:"Moderate", horizon:"Long-term" },
  { id:"explore-v", symbol:"V", name:"Visa", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Payments", thesis:"Payment volumes, cross-border activity and margins.", risk:"Lower", horizon:"Long-term" },
  { id:"explore-wmt", symbol:"WMT", name:"Walmart", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Consumer staples", thesis:"Defensive demand, inventory discipline and market share.", risk:"Lower", horizon:"Long-term" },
  { id:"explore-copper", symbol:"HG/USD", name:"Copper", assetClass:"commodity", venue:"Demo Macro Markets", quote:"USD", category:"Industrial metal", thesis:"Manufacturing demand, inventories and electrification.", risk:"Elevated", horizon:"Swing" },
  { id:"explore-naturalgas", symbol:"NG/USD", name:"Natural Gas", assetClass:"commodity", venue:"Demo Macro Markets", quote:"USD", category:"Energy", thesis:"Weather, storage and seasonal supply-demand balance.", risk:"Elevated", horizon:"Intraday" },
  { id:"explore-usdchf", symbol:"USD/CHF", name:"US Dollar / Swiss Franc", assetClass:"fx", venue:"Demo FX Markets", quote:"CHF", category:"Major FX", thesis:"Safe-haven flows and relative monetary policy.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-audusd", symbol:"AUD/USD", name:"Australian Dollar / US Dollar", assetClass:"fx", venue:"Demo FX Markets", quote:"USD", category:"Major FX", thesis:"Commodity exposure and Asia-Pacific growth expectations.", risk:"Elevated", horizon:"Swing" },
  { id:"explore-usdcad", symbol:"USD/CAD", name:"US Dollar / Canadian Dollar", assetClass:"fx", venue:"Demo FX Markets", quote:"CAD", category:"Major FX", thesis:"Energy prices and Bank of Canada-Fed divergence.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-ftse", symbol:"UKX", name:"FTSE 100", assetClass:"index", venue:"Demo Index Markets", quote:"GBP", category:"Equity index", thesis:"Dividend concentration, sterling sensitivity and global revenue.", risk:"Moderate", horizon:"Long-term" },
  { id:"explore-nikkei", symbol:"NI225", name:"Nikkei 225", assetClass:"index", venue:"Demo Index Markets", quote:"JPY", category:"Equity index", thesis:"Japan rates, currency translation and exporter breadth.", risk:"Elevated", horizon:"Swing" },
  { id:"explore-rty", symbol:"RTY", name:"Russell 2000", assetClass:"index", venue:"Demo Index Markets", quote:"USD", category:"Equity index", thesis:"Small-cap financing conditions and domestic demand.", risk:"Elevated", horizon:"Swing" },
  { id:"explore-tlt", symbol:"TLT", name:"US Treasury 20+ Year", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"Rates ETF", thesis:"Duration exposure, term premium and inflation expectations.", risk:"Moderate", horizon:"Long-term" },
  { id:"explore-eem", symbol:"EEM", name:"Emerging Markets ETF", assetClass:"equity", venue:"Demo Equity Markets", quote:"USD", category:"ETF", thesis:"Dollar conditions, regional breadth and capital flows.", risk:"Elevated", horizon:"Long-term" },
];

export type DemoMechanicsChat = {
  id: string;
  title: string;
  topic: string;
  prompt: string;
  response: string;
  followUp: string;
  method: string;
  updated: string;
};

export const DEMO_MECHANICS_CHATS: DemoMechanicsChat[] = [
  {id:"chat-01",title:"Why did the vector move toward buyers?",topic:"Order flow",prompt:"What changed in the latest order-flow reading?",response:"The sample trace shows aggressive buying increased relative to selling while displayed liquidity stayed comparatively balanced. That combination can move the bullish component without proving that price must rise.",followUp:"Compare the trade-flow window with the book snapshot and check whether both observations are fresh.",method:"Seven-force vector · OFI + liquidity",updated:"Today · sample"},
  {id:"chat-02",title:"Understanding liquidity imbalance",topic:"Market depth",prompt:"Does a positive book imbalance mean buyers will win?",response:"No. It describes the visible resting orders at the observed moment. Orders can be cancelled, replenished or consumed; treat it as a state variable rather than a forecast.",followUp:"Inspect depth changes alongside executed trades and spread.",method:"Order-book state · LQTY",updated:"Today · sample"},
  {id:"chat-03",title:"What is output spacing?",topic:"Vector geometry",prompt:"Why track the distance between two decision vectors?",response:"Spacing measures how much the recorded output changed between observations. A large movement can indicate a regime transition or unstable inputs; it is not a return or confidence score.",followUp:"Compare spacing with event intensity and input coverage.",method:"Vector distance · temporal comparison",updated:"Yesterday · sample"},
  {id:"chat-04",title:"Funding pressure explained",topic:"Derivatives",prompt:"How should I read a funding rate?",response:"Funding is a periodic transfer between sides of a perpetual contract. It can reveal positioning pressure, but extreme funding can persist and does not independently identify a reversal.",followUp:"Read funding with basis, open interest and spot flow.",method:"Derivatives state · funding + basis",updated:"Yesterday · sample"},
  {id:"chat-05",title:"Separating volume from volatility",topic:"Risk",prompt:"Are high volume and high volatility the same thing?",response:"No. Volume measures activity; volatility measures price variation. High activity can occur in a tight range, while thin liquidity can produce large price changes on modest volume.",followUp:"Review volume, realized range and spread as separate dimensions.",method:"Feature decomposition · VOL",updated:"Yesterday · sample"},
  {id:"chat-06",title:"Reading the attention matrix",topic:"Model mechanics",prompt:"What does a strong attention link mean?",response:"It records how the current implementation weights one feature relative to another during aggregation. It is a model calculation, not evidence of causation or an explanation of market intent.",followUp:"Inspect the raw feature values and versioned calculation trace.",method:"Attend · feature interaction",updated:"2 days ago · sample"},
  {id:"chat-07",title:"When should missing data stay missing?",topic:"Data quality",prompt:"Can we fill unavailable inputs with zero?",response:"Only if the feature definition explicitly treats zero as an observed value. Missing and zero are different states; silently substituting zero can distort normalization and decision gates.",followUp:"Check the source coverage flags and preserve null values.",method:"Coverage validation · missingness",updated:"2 days ago · sample"},
  {id:"chat-08",title:"Spot and perpetual basis",topic:"Derivatives",prompt:"What does a widening basis tell us?",response:"It shows the price gap between related spot and derivatives instruments. The interpretation depends on contract design, funding, expiry and venue quality.",followUp:"Compare the basis with funding and synchronized spot quotes.",method:"Basis analysis · cross-market",updated:"2 days ago · sample"},
  {id:"chat-09",title:"How liquidation pressure enters",topic:"Risk",prompt:"Do liquidation events predict a trend?",response:"They are forced position closures and can amplify short-term movement. Their meaning depends on side, size, venue and surrounding liquidity; event counts alone are incomplete.",followUp:"Inspect liquidation side and size against trade flow and depth.",method:"Liquidation feature · LIQ",updated:"3 days ago · sample"},
  {id:"chat-10",title:"A first look at set overlap",topic:"Set theory",prompt:"What does the intersection of two event sets show?",response:"It counts events shared by both defined sets. The result depends on the membership rules and time window; overlap is descriptive, not causal.",followUp:"Read the set definitions before comparing intersection and union.",method:"Measure ledger · intersection / union",updated:"3 days ago · sample"},
  {id:"chat-11",title:"Why event time matters",topic:"Backtesting",prompt:"Why must a simulated fill happen after the signal?",response:"A fill on the same event that created the signal can leak information from the future into the simulation. Requiring a later eligible event helps preserve event-time causality.",followUp:"Inspect signal timestamps, fill timestamps and pending orders.",method:"Replay engine · event ordering",updated:"3 days ago · sample"},
  {id:"chat-12",title:"Transaction costs in replay",topic:"Backtesting",prompt:"Why can a profitable gross replay become negative net?",response:"Fees, spread, slippage, market impact and funding all reduce realized equity. Small edges are particularly sensitive to realistic execution assumptions.",followUp:"Run cost stress scenarios and compare gross with net returns.",method:"Execution model · cost accounting",updated:"4 days ago · sample"},
  {id:"chat-13",title:"Drawdown versus volatility",topic:"Portfolio risk",prompt:"Which one tells me how bad a loss could feel?",response:"Drawdown measures decline from a prior equity peak. Volatility measures dispersion of returns. They answer different questions and should be reviewed together.",followUp:"Review maximum drawdown, recovery time and downside volatility.",method:"Portfolio analytics · risk measures",updated:"4 days ago · sample"},
  {id:"chat-14",title:"How to compare two strategies",topic:"Research design",prompt:"Can I select the strategy with the highest backtest return?",response:"Not from return alone. Compare out-of-sample performance, drawdown, turnover, costs, stability across regimes and the amount of data supporting each result.",followUp:"Use walk-forward splits and keep a final untouched evaluation period.",method:"Validation · walk-forward",updated:"4 days ago · sample"},
  {id:"chat-15",title:"What makes a quote stale?",topic:"Data quality",prompt:"Why does quote age matter to a decision?",response:"A price or book snapshot can stop representing current conditions when events arrive late or streams disconnect. A freshness gate should use timestamps and explicit limits.",followUp:"Compare source timestamps and monitor stream gaps.",method:"Data validation · freshness",updated:"5 days ago · sample"},
  {id:"chat-16",title:"Interpreting open interest",topic:"Derivatives",prompt:"Does rising open interest mean new buyers?",response:"Open interest counts outstanding contracts. Every contract has both a long and a short side, so the change alone does not reveal directional ownership.",followUp:"Combine OI change with price, aggressor flow and liquidation side.",method:"Derivatives state · OIΔ",updated:"5 days ago · sample"},
  {id:"chat-17",title:"What is a regime shift?",topic:"Macro research",prompt:"How can I tell if a market regime changed?",response:"Look for persistent changes in volatility, correlation, liquidity and response to macro events. A single sharp observation is not enough to establish a new regime.",followUp:"Compare rolling distributions and test stability across multiple windows.",method:"Regime analysis · multi-horizon",updated:"5 days ago · sample"},
  {id:"chat-18",title:"Why version the algorithm?",topic:"Reproducibility",prompt:"Why pin a strategy version to a replay?",response:"A version pin preserves the exact rules and parameters used. Without it, later changes can make an old result impossible to reproduce.",followUp:"Store the version, parameter snapshot, data range and execution assumptions.",method:"Research audit · version control",updated:"6 days ago · sample"},
  {id:"chat-19",title:"Understanding spread limits",topic:"Execution risk",prompt:"Why can a signal be rejected when direction looks clear?",response:"A wide or stale spread can make the apparent edge uneconomic or unreliable. Directional alignment does not remove execution risk.",followUp:"Check spread in basis points, quote age and venue liquidity.",method:"Decision gates · spread + freshness",updated:"6 days ago · sample"},
  {id:"chat-20",title:"Building a balanced watchlist",topic:"Portfolio construction",prompt:"How should I organize a multi-market watchlist?",response:"Group instruments by exposure, liquidity, currency and risk driver. Several symbols can represent the same underlying factor, so count shared exposure rather than just positions.",followUp:"Map correlations, currency risk and concentration before sizing anything.",method:"Portfolio research · exposure mapping",updated:"1 week ago · sample"},
];

export const DEMO_CONTENT_NOTICE = "Illustrative demo content only. No live quote, broker execution, verified return or personal account activity is represented.";
