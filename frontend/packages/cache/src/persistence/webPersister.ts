import type { Persister, PersistedClient } from "@tanstack/query-persist-client-core";
import { compactPersistedClient, deserializePersistedClient, serializePersistedClient } from "../serialization";

const DB_NAME = "qoin-private-query-cache";
const DB_VERSION = 1;
const SNAPSHOTS = "snapshots";
const KEYS = "keys";
const SNAPSHOT_KEY = "qoin-query-snapshot-v1";
let generation = 0;
type EncryptedSnapshot = { iv: Uint8Array; ciphertext: ArrayBuffer };

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    if (typeof indexedDB === "undefined") return reject(new Error("IndexedDB unavailable"));
    const request = indexedDB.open(DB_NAME, DB_VERSION);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(SNAPSHOTS)) db.createObjectStore(SNAPSHOTS);
      if (!db.objectStoreNames.contains(KEYS)) db.createObjectStore(KEYS);
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("Could not open encrypted Qoin cache"));
  });
}
function requestValue<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("IndexedDB request failed"));
  });
}
async function getKey(db: IDBDatabase): Promise<CryptoKey> {
  if (!globalThis.crypto?.subtle) throw new Error("Web Crypto unavailable; refusing plaintext persistence");
  const existing = await requestValue(db.transaction(KEYS, "readonly").objectStore(KEYS).get(SNAPSHOT_KEY)) as CryptoKey | undefined;
  if (existing) return existing;
  const candidate = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
  try {
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(KEYS, "readwrite");
      tx.objectStore(KEYS).add(candidate, SNAPSHOT_KEY);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("Encryption-key transaction failed"));
      tx.onabort = () => reject(tx.error ?? new Error("Encryption-key transaction aborted"));
    });
    return candidate;
  } catch {
    const winner = await requestValue(db.transaction(KEYS, "readonly").objectStore(KEYS).get(SNAPSHOT_KEY)) as CryptoKey | undefined;
    if (winner) return winner;
    throw new Error("Could not establish a stable Qoin cache key");
  }
}
async function removeSnapshot(db?: IDBDatabase): Promise<void> {
  generation += 1;
  const ownDb = db ?? await openDb();
  try {
    await new Promise<void>((resolve, reject) => {
      const tx = ownDb.transaction(SNAPSHOTS, "readwrite");
      tx.objectStore(SNAPSHOTS).delete(SNAPSHOT_KEY);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("Could not clear encrypted Qoin snapshot"));
      tx.onabort = () => reject(tx.error ?? new Error("Snapshot removal aborted"));
    });
  } finally { if (!db) ownDb.close(); }
}
async function readClient(currentGeneration: number): Promise<PersistedClient | undefined> {
  const db = await openDb();
  try {
    const stored = await requestValue(db.transaction(SNAPSHOTS, "readonly").objectStore(SNAPSHOTS).get(SNAPSHOT_KEY)) as EncryptedSnapshot | string | undefined;
    if (typeof stored === "string") { await removeSnapshot(db); return undefined; }
    if (!stored) return undefined;
    const key = await getKey(db);
    if (currentGeneration !== generation) return undefined;
    const iv = new Uint8Array(stored.iv).buffer as ArrayBuffer;
    const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv }, key, stored.ciphertext);
    if (currentGeneration !== generation) return undefined;
    return deserializePersistedClient(new TextDecoder().decode(plain));
  } finally { db.close(); }
}
async function writeClient(client: PersistedClient): Promise<void> {
  const currentGeneration = generation;
  const db = await openDb();
  try {
    const key = await getKey(db);
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const payload = new TextEncoder().encode(serializePersistedClient(compactPersistedClient(client)));
    const ciphertext = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, payload);
    if (currentGeneration !== generation) return;
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(SNAPSHOTS, "readwrite");
      tx.objectStore(SNAPSHOTS).put({ iv, ciphertext } satisfies EncryptedSnapshot, SNAPSHOT_KEY);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("Encrypted Qoin cache write failed"));
      tx.onabort = () => reject(tx.error ?? new Error("Encrypted Qoin cache write aborted"));
    });
  } finally { db.close(); }
}
let memoryFallback: PersistedClient | undefined;
export const webQoinPersister: Persister = {
  persistClient: async client => {
    const compacted = compactPersistedClient(client);
    try { await writeClient(compacted); memoryFallback = undefined; }
    catch { memoryFallback = compacted; }
  },
  restoreClient: async () => {
    const currentGeneration = generation;
    try {
      const restored = await readClient(currentGeneration);
      return currentGeneration === generation ? restored ?? memoryFallback : undefined;
    } catch { return currentGeneration === generation ? memoryFallback : undefined; }
  },
  removeClient: async () => { memoryFallback = undefined; try { await removeSnapshot(); } catch { /* remain memory-only */ } },
};
