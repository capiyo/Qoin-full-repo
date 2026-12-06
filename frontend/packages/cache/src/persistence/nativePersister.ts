import type { Persister } from "@tanstack/query-persist-client-core";
import * as SecureStore from "expo-secure-store";
import * as Crypto from "expo-crypto";
import { MMKV } from "react-native-mmkv";
import { compactPersistedClient, deserializePersistedClient, serializePersistedClient } from "../serialization";

const KEY_ID = "qoin.query-cache.encryption-key";
const SNAPSHOT_KEY = "QOIN_QUERY_CACHE_V1";
const KEY_OPTIONS = { keychainAccessible: SecureStore.AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY } as const;
let store: MMKV | undefined;
let startupError: unknown;
let memorySnapshot: string | undefined;
let generation = 0;

async function initialize(): Promise<MMKV | undefined> {
  try {
    let key = await SecureStore.getItemAsync(KEY_ID);
    if (key && !/^[\x21-\x7e]{16}$/.test(key)) {
      await SecureStore.deleteItemAsync(KEY_ID);
      key = null;
    }
    if (!key) {
      const bytes = await Crypto.getRandomBytesAsync(16);
      const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
      key = Array.from(bytes, byte => alphabet[byte % alphabet.length]).join("");
      await SecureStore.setItemAsync(KEY_ID, key, KEY_OPTIONS);
    }
    store = new MMKV({ id: "qoin-query-cache-v1", encryptionKey: key });
    return store;
  } catch (error) { startupError = error; store = undefined; return undefined; }
}
export const nativeQoinCacheReady = initialize();

export const nativeQoinPersister: Persister = {
  persistClient: async client => {
    const currentGeneration = generation;
    const serialized = serializePersistedClient(compactPersistedClient(client));
    const active = await nativeQoinCacheReady;
    if (currentGeneration !== generation) return;
    if (!active) { memorySnapshot = serialized; return; }
    try { active.set(SNAPSHOT_KEY, serialized); }
    catch (error) { startupError = error; memorySnapshot = serialized; }
  },
  restoreClient: async () => {
    const currentGeneration = generation;
    const active = await nativeQoinCacheReady;
    if (currentGeneration !== generation) return undefined;
    let serialized: string | undefined;
    try { serialized = active?.getString(SNAPSHOT_KEY) ?? memorySnapshot; }
    catch { serialized = memorySnapshot; }
    if (!serialized || currentGeneration !== generation) return undefined;
    try {
      const restored = deserializePersistedClient(serialized);
      return currentGeneration === generation ? restored : undefined;
    }
    catch { try { active?.delete(SNAPSHOT_KEY); } catch { /* memory fallback only */ } memorySnapshot = undefined; return undefined; }
  },
  removeClient: async () => {
    generation += 1;
    const active = await nativeQoinCacheReady;
    try { active?.delete(SNAPSHOT_KEY); } catch (error) { startupError = error; }
    memorySnapshot = undefined;
  },
};
export function isNativeQoinCachePersistent(): boolean { return Boolean(store) && startupError === undefined; }
