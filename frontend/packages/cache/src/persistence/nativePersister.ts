import type { Persister } from "@tanstack/query-persist-client-core";
import * as SecureStore from "expo-secure-store";
import * as Crypto from "expo-crypto";
import { compactPersistedClient, deserializePersistedClient, serializePersistedClient } from "../serialization";

// Avoid a static native import: a missing/unlinked MMKV module must be caught
// during initialization rather than crashing the app while loading its JS bundle.
type MMKVStore = import("react-native-mmkv").MMKV;
declare const __DEV__: boolean;

const ENCRYPTION_KEY_ID = "future.query-cache.encryption-key";
const SNAPSHOT_KEY = "FUTURE_QUERY_CACHE_V1";
const KEY_OPTIONS = { keychainAccessible: SecureStore.AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY } as const;

let store: MMKVStore | undefined;
let startupFailure: unknown;
let memorySnapshot: string | undefined;
let persistenceGeneration = 0;

async function initialize(): Promise<MMKVStore | undefined> {
  try {
    let key = await SecureStore.getItemAsync(ENCRYPTION_KEY_ID);
    // MMKV 2.12.x AES-128 requires a key of at most 16 UTF-8 bytes.
    if (key && !/^[\x21-\x7E]{16}$/.test(key)) {
      await SecureStore.deleteItemAsync(ENCRYPTION_KEY_ID);
      key = null;
    }
    if (!key) {
      const bytes = await Crypto.getRandomBytesAsync(16);
      const alphabet = Array.from({ length: 94 }, (_, index) => String.fromCharCode(33 + index)).join("");
      key = Array.from(bytes, byte => alphabet[byte % alphabet.length]).join("");
      await SecureStore.setItemAsync(ENCRYPTION_KEY_ID, key, KEY_OPTIONS);
    }
    const { MMKV } = require("react-native-mmkv") as typeof import("react-native-mmkv");
    const nextStore = new MMKV({ id: "future-query-cache-v2", encryptionKey: key });
    const migrationMarker = "storage.migration.encrypted-cache-v2";
    if (nextStore.getBoolean(migrationMarker) !== true) {
      // Import the previous encrypted app snapshot and the historical shared
      // plaintext MMKV snapshot into the encrypted destination. Delete only
      // the migrated cache key; other legacy values (including auth state)
      // remain untouched for their owning migration.
      const previousEncrypted = new MMKV({ id: "future-query-cache-v1", encryptionKey: key });
      const previousPlain = new MMKV({ id: "app-cache" });
      const existing = nextStore.getString(SNAPSHOT_KEY);
      const legacySnapshot = previousEncrypted.getString(SNAPSHOT_KEY)
        ?? previousPlain.getString(SNAPSHOT_KEY)
        ?? previousPlain.getString("FUNSPOT_QUERY_CACHE");
      if (!existing && legacySnapshot) nextStore.set(SNAPSHOT_KEY, legacySnapshot);
      if (legacySnapshot || existing) {
        previousEncrypted.delete(SNAPSHOT_KEY);
        previousPlain.delete(SNAPSHOT_KEY);
        previousPlain.delete("FUNSPOT_QUERY_CACHE");
      }
      // The marker is written last so interrupted migrations retry safely.
      nextStore.set(migrationMarker, true);
    }
    store = nextStore;
    return store;
  } catch (error) {
    startupFailure = error;
    store = undefined;
    if (typeof __DEV__ !== "undefined" && __DEV__) console.warn("[future-cache] encrypted MMKV unavailable; using memory-only cache", error);
    return undefined;
  }
}

/** Resolve before the persistence provider mounts; never use plaintext disk fallback. */
export const nativeCacheReady: Promise<MMKVStore | undefined> = initialize();

export const nativeQueryPersister: Persister = {
  persistClient: async client => {
    const generation = persistenceGeneration;
    const serialized = serializePersistedClient(compactPersistedClient(client));
    const active = await nativeCacheReady;
    if (generation !== persistenceGeneration) return;
    if (!active) { memorySnapshot = serialized; return; }
    try { active.set(SNAPSHOT_KEY, serialized); }
    catch (error) {
      startupFailure = error;
      memorySnapshot = serialized;
      if (typeof __DEV__ !== "undefined" && __DEV__) console.warn("[future-cache] encrypted MMKV write failed", error);
    }
  },
  restoreClient: async () => {
    const active = await nativeCacheReady;
    let serialized: string | undefined;
    try { serialized = active?.getString(SNAPSHOT_KEY) ?? memorySnapshot; }
    catch (error) {
      if (typeof __DEV__ !== "undefined" && __DEV__) console.warn("[future-cache] encrypted MMKV read failed", error);
      serialized = memorySnapshot;
    }
    if (!serialized) return undefined;
    try { return deserializePersistedClient(serialized); }
    catch {
      try { active?.delete(SNAPSHOT_KEY); } catch { /* memory-only fallback */ }
      memorySnapshot = undefined;
      return undefined;
    }
  },
  removeClient: async () => {
    persistenceGeneration += 1;
    const active = await nativeCacheReady;
    try { active?.delete(SNAPSHOT_KEY); }
    catch (error) {
      startupFailure = error;
      if (typeof __DEV__ !== "undefined" && __DEV__) console.warn("[future-cache] encrypted MMKV delete failed", error);
    }
    memorySnapshot = undefined;
  },
};

export function isNativeCachePersistent(): boolean {
  return Boolean(store) && startupFailure === undefined;
}
