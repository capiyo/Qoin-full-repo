import { QueryClient } from "@tanstack/react-query";
import type { DehydrateOptions } from "@tanstack/react-query";

const DAY = 24 * 60 * 60 * 1000;
const INACTIVE_QUERY_GC_TIME = 30 * 60 * 1000;
const MAX_IN_MEMORY_QUERIES = 250;
const PERSISTED_DOMAINS = new Set([
  "archivedSymbols", "brokerSelections", "algorithmSelections", "notificationPreferences",
  "notifications", "researchExperiments", "backtestResults", "qoinVector", "qoinVectorHistory",
  "marketCoverage", "datasetManifests", "strategy", "algorithmCatalogue", "brokerCatalogue",
  "preferences", "paperSession", "paperSessionHistory", "investmentPlan", "news", "instruments",
  "calendar", "setLedger", "marketEvents", "marketHorizons",
]);

const SECRET_FIELD = /(^auth$|(^|[_-])auth[_-]?(token|header|secret|credential)|session[_-]?(token|secret|credential|cookie)|token|password|passwd|secret|credential|authorization|api.?key|access.?key|private.?key|cookie|bearer|jwt)/i;
const CREDENTIAL_STRING = /^(?:Bearer\s+\S+|eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+|gh[pousr]_[A-Za-z0-9_]{20,})$/i;

export function containsCredential(value: unknown, depth = 0): boolean {
  if (depth > 16) return true;
  if (typeof value === "string") return CREDENTIAL_STRING.test(value);
  if (value === null || typeof value !== "object") return false;
  if (Array.isArray(value)) return value.some(item => containsCredential(item, depth + 1));
  return Object.entries(value as Record<string, unknown>).some(([key, child]) => SECRET_FIELD.test(key) || containsCredential(child, depth + 1));
}

export const qoinDehydrateOptions: DehydrateOptions = {
  shouldDehydrateQuery: query => {
    const domain = query.queryKey[0];
    return query.state.status === "success"
      && query.state.data !== undefined
      && typeof domain === "string"
      && PERSISTED_DOMAINS.has(domain)
      && !containsCredential(query.queryKey)
      && !containsCredential(query.state.data);
  },
  shouldDehydrateMutation: () => false,
};

export function createQoinQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: 15_000,
        gcTime: INACTIVE_QUERY_GC_TIME,
        networkMode: "offlineFirst",
        retry: 2,
        retryDelay: attempt => Math.min(1000 * 2 ** attempt, 8000),
        refetchOnWindowFocus: true,
        refetchOnReconnect: true,
      },
      mutations: { networkMode: "online", retry: 0 },
    },
  });
}

export const qoinQueryClient = createQoinQueryClient();

// Bound the shared in-memory cache on web, mobile and the Tauri desktop shell.
// Active observers and in-flight requests are never evicted; least-recently
// updated inactive queries are removed first.
let trimmingQoinCache = false;
qoinQueryClient.getQueryCache().subscribe(event => {
  if (trimmingQoinCache || (event.type !== "updated" && event.type !== "observerRemoved")) return;
  const cache = qoinQueryClient.getQueryCache();
  const all = cache.getAll();
  const excess = all.length - MAX_IN_MEMORY_QUERIES;
  if (excess <= 0) return;
  const candidates = all
    .filter(query => !query.isActive() && query.state.fetchStatus !== "fetching")
    .sort((a, b) => {
      const aTime = Math.max(a.state.dataUpdatedAt, a.state.errorUpdatedAt);
      const bTime = Math.max(b.state.dataUpdatedAt, b.state.errorUpdatedAt);
      return aTime - bTime;
    });
  if (!candidates.length) return;
  trimmingQoinCache = true;
  try {
    for (const query of candidates.slice(0, excess)) cache.remove(query);
  } finally {
    trimmingQoinCache = false;
  }
});

const CACHE_POLICY: Array<{ match: RegExp; domain: string; staleTime: number }> = [
  { match: /\/me\/preferences(?:\?|$)/, domain: "preferences", staleTime: 5 * 60_000 },
  { match: /\/market-data\/coverage(?:\?|$)/, domain: "marketCoverage", staleTime: 60_000 },
  { match: /\/datasets(?:\?|$)|\/market-data\/datasets(?:\?|$)|\/dataset-manifests(?:\?|$)/, domain: "datasetManifests", staleTime: 60_000 },
  { match: /\/market-data\/candles(?:\?|$)/, domain: "marketCandles", staleTime: 30_000 },
  { match: /\/state(?:\?|$)/, domain: "marketState", staleTime: 2_000 },
  { match: /\/vector\/history(?:\?|$)|\/market-vector\/history(?:\?|$)/, domain: "qoinVectorHistory", staleTime: 15_000 },
  { match: /\/vector(?:\?|$)|\/market-vector(?:\?|$)/, domain: "qoinVector", staleTime: 2_000 },
  { match: /\/strategy(?:\?|$)/, domain: "strategy", staleTime: 60_000 },
  { match: /\/algorithm-catalogue(?:\?|$)|\/algorithms(?:\?|$)/, domain: "algorithmCatalogue", staleTime: 5 * 60_000 },
  { match: /\/broker-accounts(?:\?|$)/, domain: "brokerAccounts", staleTime: 30_000 },
  { match: /\/brokers(?:\?|$)/, domain: "brokerCatalogue", staleTime: 5 * 60_000 },
  { match: /\/trading\/readiness(?:\?|$)/, domain: "brokerReadiness", staleTime: 10_000 },
  { match: /\/notifications\/preferences(?:\?|$)/, domain: "notificationPreferences", staleTime: 5 * 60_000 },
  { match: /\/notifications(?:\?|$)/, domain: "notifications", staleTime: 30_000 },
  { match: /\/research-experiments(?:\?|$)/, domain: "researchExperiments", staleTime: 30_000 },
  { match: /\/backtest(?:\/|\?|$)|\/walk-forward(?:\/|\?|$)/, domain: "backtestResults", staleTime: 60_000 },
  { match: /\/operating-cycle(?:\?|$)/, domain: "operatingCycle", staleTime: 5_000 },
  { match: /\/paper-session\/history(?:\?|$)|\/paper-session\/runs(?:\?|$)/, domain: "paperSessionHistory", staleTime: 15_000 },
  { match: /\/paper-session(?:\?|$)/, domain: "paperSession", staleTime: 5_000 },
  { match: /\/investment-plan(?:\?|$)/, domain: "investmentPlan", staleTime: 60_000 },
  { match: /\/me\/algorithm-selections(?:\?|$)/, domain: "algorithmSelections", staleTime: 60_000 },
  { match: /\/me\/algorithm-decision(?:\?|$)/, domain: "algorithmDecision", staleTime: 3_000 },
  { match: /\/news(?:\?|$)/, domain: "news", staleTime: 2 * 60_000 },
  { match: /\/instruments(?:\?|$)/, domain: "instruments", staleTime: 5 * 60_000 },
  { match: /\/calendar(?:\?|$)/, domain: "calendar", staleTime: 10 * 60_000 },
  { match: /\/set-ledger(?:\?|$)/, domain: "setLedger", staleTime: 5_000 },
  { match: /\/events(?:\?|$)/, domain: "marketEvents", staleTime: 10_000 },
  { match: /\/market-horizons(?:\?|$)/, domain: "marketHorizons", staleTime: 5_000 },
  { match: /\/research\/experiments(?:\?|$)/, domain: "researchExperiments", staleTime: 30_000 },
];

export function cachePolicyForPath(path: string): { domain: string; staleTime: number } | null {
  const match = CACHE_POLICY.find(policy => policy.match.test(path));
  return match ? { domain: match.domain, staleTime: match.staleTime } : null;
}

export function qoinRequestKey(userId: string, path: string): readonly unknown[] | null {
  const policy = cachePolicyForPath(path);
  if (!policy) return null;
  const [pathname, query = ""] = path.split("?", 2);
  const safeParams = new URLSearchParams(query);
  const secretKeys: string[] = [];
  safeParams.forEach((_value, key) => { if (SECRET_FIELD.test(key)) secretKeys.push(key); });
  for (const key of secretKeys) safeParams.delete(key);
  const normalized = safeParams.toString();
  return [policy.domain, userId || "public", pathname + (normalized ? "?" + normalized : "")] as const;
}

export function invalidateQoinCachesForMutation(client: QueryClient, path: string, method: string): void {
  if (!method || /^(GET|HEAD|OPTIONS)$/i.test(method)) return;
  const route = path.split("?")[0].replace(/^https?:\/\/[^/]+/i, "").split("/").filter(Boolean);
  const apiIndex = route.indexOf("api");
  const parts = apiIndex >= 0 ? route.slice(apiIndex + 2) : route;
  const root = parts[0];
  const prefixes: string[][] = [];
  if (root === "notifications") prefixes.push(["notifications"], ["notificationPreferences"]);
  else if (root === "me") prefixes.push(["preferences"], ["archivedSymbols"], ["brokerSelections"], ["algorithmSelections"]);
  else if (root === "trading" || root === "broker-accounts" || root === "brokers") prefixes.push(["brokerAccounts"], ["brokerCatalogue"], ["brokerReadiness"]);
  else if (root === "operating-cycle") prefixes.push(["operatingCycle"], ["paperSession"]);
  else if (root === "paper-session") prefixes.push(["paperSession"], ["paperSessionHistory"], ["operatingCycle"]);
  else if (root === "investment-plan") prefixes.push(["investmentPlan"]);
  else if (root === "orders") prefixes.push(["brokerAccounts"], ["brokerReadiness"], ["notifications"]);
  else if (root === "research" || root === "research-experiments") prefixes.push(["researchExperiments"], ["backtestResults"]);
  else if (root === "backtest" || root === "walk-forward") prefixes.push(["backtestResults"], ["researchExperiments"]);
  else if (root === "market-data") prefixes.push(["marketCoverage"], ["datasetManifests"], ["qoinVector"], ["qoinVectorHistory"]);
  else if (root === "vector" || root === "market-vector" || root === "state") prefixes.push(["qoinVector"], ["qoinVectorHistory"]);
  for (const queryKey of prefixes) void client.invalidateQueries({ queryKey });
}

let activePersister: { removeClient?: () => PromiseLike<void> | void } | undefined;

export function setQoinCachePersister(persister: { removeClient?: () => PromiseLike<void> | void } | undefined): void {
  activePersister = persister;
}

export async function clearQoinPrivateCache(broadcast = true): Promise<void> {
  await qoinQueryClient.cancelQueries();
  qoinQueryClient.clear();
  await activePersister?.removeClient?.();
  if (broadcast && typeof BroadcastChannel !== "undefined") {
    const channel = new BroadcastChannel("qoin-private-cache-boundary");
    channel.postMessage({ type: "clear-private-cache", occurredAt: Date.now() });
    channel.close();
  }
}

export function subscribeToQoinCacheBoundary(): () => void {
  if (typeof BroadcastChannel === "undefined") return () => undefined;
  const channel = new BroadcastChannel("qoin-private-cache-boundary");
  channel.onmessage = event => {
    if (event.data?.type === "clear-private-cache") void clearQoinPrivateCache(false);
  };
  return () => channel.close();
}
