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
  { id:"explore-copper", symbol:"HG/USD", name:"Copper", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Industrial metals", thesis:"Electrification, construction and manufacturing demand.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-naturalgas", symbol:"NG/USD", name:"Natural Gas", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Energy", thesis:"Weather, storage inventories, LNG flows and seasonal demand.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-platinum", symbol:"XPT/USD", name:"Platinum", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Precious metals", thesis:"Automotive catalysts, industrial use and mine supply.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-palladium", symbol:"XPD/USD", name:"Palladium", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Precious metals", thesis:"Vehicle catalyst demand and concentrated mining supply.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-aluminium", symbol:"ALI/USD", name:"Aluminium", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Industrial metals", thesis:"Power costs, smelting capacity and transport demand.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-nickel", symbol:"NI/USD", name:"Nickel", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Industrial metals", thesis:"Stainless steel demand, battery chemistry and Indonesian supply.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-zinc", symbol:"ZNC/USD", name:"Zinc", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Industrial metals", thesis:"Galvanizing demand, construction and mine treatment charges.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-lead", symbol:"PB/USD", name:"Lead", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Industrial metals", thesis:"Battery manufacturing, recycling and refined supply.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-ironore", symbol:"TIO/USD", name:"Iron Ore", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Bulk materials", thesis:"Steel output, Chinese construction and seaborne supply.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-uranium", symbol:"UX/USD", name:"Uranium", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Energy materials", thesis:"Nuclear fuel contracting, reactor demand and mine restarts.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-lithium", symbol:"LITH/USD", name:"Lithium", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Battery materials", thesis:"Battery manufacturing, inventories and project supply.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-cobalt", symbol:"CO/USD", name:"Cobalt", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Battery materials", thesis:"Battery chemistry shifts, refining and mine concentration.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-wheat", symbol:"ZW/USD", name:"Wheat", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Agriculture", thesis:"Weather, export corridors and global crop estimates.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-corn", symbol:"ZC/USD", name:"Corn", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Agriculture", thesis:"Feed demand, ethanol production and seasonal harvests.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-soybeans", symbol:"ZS/USD", name:"Soybeans", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Agriculture", thesis:"South American weather, crush margins and export demand.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-coffee", symbol:"KC/USD", name:"Coffee", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Soft commodities", thesis:"Growing-region weather, inventories and shipping conditions.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-sugar", symbol:"SB/USD", name:"Sugar", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Soft commodities", thesis:"Crop yields, ethanol economics and export availability.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-cotton", symbol:"CT/USD", name:"Cotton", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Soft commodities", thesis:"Textile demand, acreage decisions and crop conditions.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-cocoa", symbol:"CC/USD", name:"Cocoa", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Soft commodities", thesis:"West African crop conditions, disease and grinding demand.", risk:"Moderate", horizon:"Swing" },
  { id:"explore-lumber", symbol:"LBR/USD", name:"Lumber", assetClass:"commodity", venue:"Demo Commodity Markets", quote:"USD", category:"Forest products", thesis:"Housing starts, construction activity and mill capacity.", risk:"Moderate", horizon:"Swing" },
];

export type DemoExploreNews = { id: string; source: string; category: string; headline: string; summary: string; related: string; publishedAt: string; url: string; };

export const DEMO_EXPLORE_NEWS: DemoExploreNews[] = [
  { id:"news-01",source:"Qoin Market Desk · Demo",category:"Energy",headline:"Oil supply outlook remains sensitive to shipping routes",summary:"A sample market brief tracking freight costs, producer policy and inventory releases. This is illustrative content, not a current news report.",related:"Brent · WTI",publishedAt:"Sample brief",url:"" },
  { id:"news-02",source:"Qoin Market Desk · Demo",category:"Precious metals",headline:"Gold traders monitor real yields and central-bank demand",summary:"An illustrative overview of the drivers commonly followed in precious-metal markets.",related:"Gold · Silver",publishedAt:"Sample brief",url:"" },
  { id:"news-03",source:"Qoin Market Desk · Demo",category:"Agriculture",headline:"Weather remains a key variable for global grain supply",summary:"A sample explainer on crop conditions, export flows and seasonal supply estimates.",related:"Wheat · Corn · Soybeans",publishedAt:"Sample brief",url:"" },
  { id:"news-04",source:"Qoin Market Desk · Demo",category:"Industrial metals",headline:"Copper demand linked to grid investment and electrification",summary:"Illustrative coverage of power infrastructure, construction demand and mine output.",related:"Copper · Aluminium",publishedAt:"Sample brief",url:"" },
  { id:"news-05",source:"Qoin Market Desk · Demo",category:"Energy",headline:"Natural gas markets balance storage and weather forecasts",summary:"A sample briefing on storage levels, temperature outlooks and LNG shipping.",related:"Natural Gas",publishedAt:"Sample brief",url:"" },
  { id:"news-06",source:"Qoin Market Desk · Demo",category:"Soft commodities",headline:"Coffee supply watch focuses on Brazil and Vietnam",summary:"Illustrative coverage of growing conditions, export availability and certified stocks.",related:"Coffee",publishedAt:"Sample brief",url:"" },
  { id:"news-07",source:"Qoin Market Desk · Demo",category:"Battery materials",headline:"Battery chemistry changes reshape lithium demand assumptions",summary:"A sample explainer on cell chemistry, storage deployments and new project supply.",related:"Lithium · Cobalt",publishedAt:"Sample brief",url:"" },
  { id:"news-08",source:"Qoin Market Desk · Demo",category:"Industrial metals",headline:"Aluminium smelter economics remain tied to power prices",summary:"Illustrative market context on energy costs, capacity and regional premiums.",related:"Aluminium",publishedAt:"Sample brief",url:"" },
  { id:"news-09",source:"Qoin Market Desk · Demo",category:"Precious metals",headline:"Platinum group metals face shifting automotive demand",summary:"A sample market note on catalyst demand, substitution and mine concentration.",related:"Platinum · Palladium",publishedAt:"Sample brief",url:"" },
  { id:"news-10",source:"Qoin Market Desk · Demo",category:"Agriculture",headline:"Soybean export flows connect South American harvests to global buyers",summary:"Illustrative coverage of harvest timing, port logistics and crushing margins.",related:"Soybeans",publishedAt:"Sample brief",url:"" },
  { id:"news-11",source:"Qoin Market Desk · Demo",category:"Agriculture",headline:"Corn demand spans animal feed, exports and ethanol",summary:"A sample guide to the demand channels that influence the corn balance sheet.",related:"Corn",publishedAt:"Sample brief",url:"" },
  { id:"news-12",source:"Qoin Market Desk · Demo",category:"Soft commodities",headline:"Sugar prices reflect crop yields and energy economics",summary:"Illustrative context on cane output, ethanol incentives and export supply.",related:"Sugar",publishedAt:"Sample brief",url:"" },
  { id:"news-13",source:"Qoin Market Desk · Demo",category:"Industrial metals",headline:"Iron ore demand follows steel production and construction activity",summary:"A sample overview of blast-furnace demand, port stocks and seaborne supply.",related:"Iron Ore",publishedAt:"Sample brief",url:"" },
  { id:"news-14",source:"Qoin Market Desk · Demo",category:"Energy materials",headline:"Uranium contracting is a long-cycle signal for nuclear fuel demand",summary:"Illustrative coverage of utility procurement, reactor fleets and mine development.",related:"Uranium",publishedAt:"Sample brief",url:"" },
  { id:"news-15",source:"Qoin Market Desk · Demo",category:"Soft commodities",headline:"Cocoa supply risks highlight the importance of crop monitoring",summary:"A sample explainer on West African production, disease pressure and grindings.",related:"Cocoa",publishedAt:"Sample brief",url:"" },
  { id:"news-16",source:"Qoin Market Desk · Demo",category:"Soft commodities",headline:"Cotton demand tracks textile activity and acreage decisions",summary:"Illustrative market context on mill use, crop progress and export competition.",related:"Cotton",publishedAt:"Sample brief",url:"" },
  { id:"news-17",source:"Qoin Market Desk · Demo",category:"Industrial metals",headline:"Nickel supply growth puts focus on refining capacity",summary:"A sample briefing on stainless steel, battery demand and regional production.",related:"Nickel",publishedAt:"Sample brief",url:"" },
  { id:"news-18",source:"Qoin Market Desk · Demo",category:"Industrial metals",headline:"Zinc and lead markets follow mine output and recycling",summary:"Illustrative coverage of treatment charges, smelter runs and battery recycling.",related:"Zinc · Lead",publishedAt:"Sample brief",url:"" },
  { id:"news-19",source:"Qoin Market Desk · Demo",category:"Forest products",headline:"Lumber demand connects housing activity to mill capacity",summary:"A sample overview of construction demand, inventories and production decisions.",related:"Lumber",publishedAt:"Sample brief",url:"" },
  { id:"news-20",source:"Qoin Market Desk · Demo",category:"Markets",headline:"Cross-commodity relationships matter during macro regime shifts",summary:"An illustrative primer on how currencies, rates, energy and industrial demand can interact.",related:"Commodities",publishedAt:"Sample brief",url:"" },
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
