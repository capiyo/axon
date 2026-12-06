import type { Persister } from "@tanstack/query-persist-client-core";
import * as SecureStore from "expo-secure-store";
import * as Crypto from "expo-crypto";
import { MMKV } from "react-native-mmkv";
import { compactPersistedClient, deserializePersistedClient, serializePersistedClient } from "../serialization";

const ENCRYPTION_KEY_ID = "future.query-cache.encryption-key";
const SNAPSHOT_KEY = "FUTURE_QUERY_CACHE_V1";
const KEY_OPTIONS = { keychainAccessible: SecureStore.AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY } as const;

let store: MMKV | undefined;
let startupFailure: unknown;
let memorySnapshot: string | undefined;
let persistenceGeneration = 0;

async function initialize(): Promise<MMKV | undefined> {
  try {
    let key = await SecureStore.getItemAsync(ENCRYPTION_KEY_ID);
    if (key && !/^[\x21-\x7e]{16}$/.test(key)) {
      await SecureStore.deleteItemAsync(ENCRYPTION_KEY_ID);
      key = null;
    }
    if (!key) {
      const random = await Crypto.getRandomBytesAsync(16);
      const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
      key = Array.from(random, byte => alphabet[byte % alphabet.length]).join("");
      await SecureStore.setItemAsync(ENCRYPTION_KEY_ID, key, KEY_OPTIONS);
    }
    store = new MMKV({ id: "future-query-cache-v1", encryptionKey: key });
    return store;
  } catch (error) {
    startupFailure = error;
    store = undefined;
    return undefined;
  }
}

export const nativeCacheReady = initialize();

export const nativeQueryPersister: Persister = {
  persistClient: async client => {
    const generation = persistenceGeneration;
    const serialized = serializePersistedClient(compactPersistedClient(client));
    const active = await nativeCacheReady;
    if (generation !== persistenceGeneration) return;
    if (!active) { memorySnapshot = serialized; return; }
    try { active.set(SNAPSHOT_KEY, serialized); }
    catch (error) { startupFailure = error; memorySnapshot = serialized; }
  },
  restoreClient: async () => {
    const active = await nativeCacheReady;
    let serialized: string | undefined;
    try { serialized = active?.getString(SNAPSHOT_KEY) ?? memorySnapshot; }
    catch { serialized = memorySnapshot; }
    if (!serialized) return undefined;
    try { return deserializePersistedClient(serialized); }
    catch {
      try { active?.delete(SNAPSHOT_KEY); } catch { /* retain memory-only fallback */ }
      memorySnapshot = undefined;
      return undefined;
    }
  },
  removeClient: async () => {
    persistenceGeneration += 1;
    const active = await nativeCacheReady;
    try { active?.delete(SNAPSHOT_KEY); } catch (error) { startupFailure = error; }
    memorySnapshot = undefined;
  },
};

export function isNativeCachePersistent(): boolean {
  return Boolean(store) && startupFailure === undefined;
}
