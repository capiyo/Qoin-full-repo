import type { PersistedClient } from "@tanstack/query-persist-client-core";

const TYPE_TAG = "__qoin_cache_type";
const MAX_QUERIES = 150;
const MAX_BYTES = 2_000_000;
const LIST_LIMIT = 50;
const HIGH_VOLUME_LIST = /^(items|notifications|events|history|experiments|trades|candles|positions|orders|fills|transactions|comments|messages)$/i;

function utf8ByteLength(value: string): number { return new TextEncoder().encode(value).byteLength; }

function bound(value: unknown, field = "", depth = 0): unknown {
  if (depth > 16) return null;
  if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) return undefined;
  if (typeof Blob !== "undefined" && value instanceof Blob) return undefined;
  if (typeof value === "string") {
    if (/^data:(image|video|audio)\//i.test(value)) return undefined;
    if (/(base64|binary|blob|bytes|data_uri|inline_data|raw_data|file_content|image_data|attachment_data)/i.test(field) && value.length > 1024) return undefined;
    if (/^(content|payload_json|text)$/i.test(field) && value.length > 64 * 1024) return undefined;
    return value;
  }
  if (Array.isArray(value)) {
    if (value.length > 0 && value.every(item => typeof item === "number" && Number.isFinite(item))) return value;
    const bounded = HIGH_VOLUME_LIST.test(field) ? value.slice(-LIST_LIMIT) : value;
    return bounded.map(item => bound(item, "", depth + 1)).filter(item => item !== undefined);
  }
  if (!value || typeof value !== "object" || value instanceof Date) return value;
  const entries = Object.entries(value as Record<string, unknown>)
    .filter(([key, child]) => !/(base64|binary|blob|bytes|data_uri|inline_data|raw_data|file_content|image_data|attachment_data)/i.test(key) || typeof child !== "string" || child.length <= 1024)
    .map(([key, child]) => [key, bound(child, key, depth + 1)] as const)
    .filter((entry): entry is readonly [string, unknown] => entry[1] !== undefined);
  return Object.fromEntries(entries);
}

export function compactPersistedClient(client: PersistedClient): PersistedClient {
  const ranked = client.clientState.queries.map((query, index) => {
    const domain = String(query.queryKey[0] ?? "");
    const next = { ...query, state: { ...query.state, data: bound(query.state.data, domain) } };
    return { index, query: next, updatedAt: query.state.dataUpdatedAt ?? 0, size: utf8ByteLength(JSON.stringify(next)) };
  }).sort((a, b) => b.updatedAt - a.updatedAt);
  const keep = new Set<number>();
  let bytes = 0;
  for (const entry of ranked) {
    if (keep.size >= MAX_QUERIES || entry.size > MAX_BYTES || bytes + entry.size > MAX_BYTES) continue;
    keep.add(entry.index);
    bytes += entry.size;
  }
  return { ...client, clientState: { ...client.clientState, queries: ranked.filter(entry => keep.has(entry.index)).map(entry => entry.query) } };
}

export function serializePersistedClient(client: PersistedClient): string {
  return JSON.stringify(client, function (key, value: unknown) {
    const original = this && typeof this === "object" ? (this as Record<string, unknown>)[key] : undefined;
    if (original instanceof Date) return { [TYPE_TAG]: "Date", value: original.toISOString() };
    if (original === undefined) return { [TYPE_TAG]: "Undefined" };
    return value;
  });
}

export function deserializePersistedClient(value: string): PersistedClient {
  const undefinedSentinel = {};
  const parsed: unknown = JSON.parse(value, (_key, item: unknown) => {
    if (!item || typeof item !== "object" || Array.isArray(item)) return item;
    const tagged = item as Record<string, unknown>;
    if (tagged[TYPE_TAG] === "Date" && typeof tagged.value === "string") return new Date(tagged.value);
    if (tagged[TYPE_TAG] === "Undefined") return undefinedSentinel;
    return item;
  });
  const restore = (item: unknown): unknown => {
    if (item === undefinedSentinel) return undefined;
    if (!item || typeof item !== "object" || item instanceof Date) return item;
    if (Array.isArray(item)) return item.map(restore);
    const record = item as Record<string, unknown>;
    for (const key of Object.keys(record)) record[key] = restore(record[key]);
    return record;
  };
  return restore(parsed) as PersistedClient;
}
