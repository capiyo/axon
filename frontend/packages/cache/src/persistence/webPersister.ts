import type { Persister, PersistedClient } from "@tanstack/query-persist-client-core";
import { compactPersistedClient, deserializePersistedClient, serializePersistedClient } from "../serialization";

const DB_NAME = "future-private-query-cache";
const DB_VERSION = 1;
const SNAPSHOTS = "snapshots";
const KEYS = "keys";
const SNAPSHOT_KEY = "future-query-snapshot-v1";
const IS_TAURI = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
let persistenceGeneration = 0;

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
    request.onerror = () => reject(request.error ?? new Error("Could not open encrypted cache"));
  });
}

function requestValue<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("IndexedDB request failed"));
  });
}

async function encryptionKey(db: IDBDatabase): Promise<CryptoKey> {
  if (IS_TAURI) {
    // The raw key is retrieved from the OS keychain / Credential Manager /
    // Secret Service and imported as non-extractable for Web Crypto use.
    const { invoke } = await import("@tauri-apps/api/core");
    const encoded = await invoke<string>("get_or_create_query_cache_key");
    if (!/^[0-9a-f]{64}$/i.test(encoded)) throw new Error("The desktop OS keyring returned an invalid cache key");
    const raw = new ArrayBuffer(32);
    const bytes = new Uint8Array(raw);
    for (let index = 0; index < bytes.length; index += 1) {
      bytes[index] = Number.parseInt(encoded.slice(index * 2, index * 2 + 2), 16);
    }
    return crypto.subtle.importKey("raw", raw, { name: "AES-GCM" }, false, ["encrypt", "decrypt"]);
  }
  const read = () => requestValue(db.transaction(KEYS, "readonly").objectStore(KEYS).get(SNAPSHOT_KEY)) as Promise<CryptoKey | undefined>;
  const existing = await read();
  if (existing) return existing;
  if (!globalThis.crypto?.subtle) throw new Error("Web Crypto unavailable; refusing plaintext persistence");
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
    const winner = await read();
    if (winner) return winner;
    throw new Error("Could not establish a stable origin cache key");
  }
}

async function readClient(): Promise<PersistedClient | undefined> {
  const db = await openDb();
  try {
    const stored = await requestValue(db.transaction(SNAPSHOTS, "readonly").objectStore(SNAPSHOTS).get(SNAPSHOT_KEY)) as EncryptedSnapshot | string | undefined;
    const key = IS_TAURI
      ? await encryptionKey(db)
      : await requestValue(db.transaction(KEYS, "readonly").objectStore(KEYS).get(SNAPSHOT_KEY)) as CryptoKey | undefined;
    if (typeof stored === "string" || (stored && !key)) {
      await removeSnapshot(db);
      return undefined;
    }
    if (!stored || !key) return undefined;
    const iv = new Uint8Array(stored.iv).buffer as ArrayBuffer;
    const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv }, key, stored.ciphertext);
    return deserializePersistedClient(new TextDecoder().decode(plain));
  } finally { db.close(); }
}

async function removeSnapshot(db?: IDBDatabase): Promise<void> {
  persistenceGeneration += 1;
  const ownDb = db ?? await openDb();
  try {
    await new Promise<void>((resolve, reject) => {
      const tx = ownDb.transaction([SNAPSHOTS, KEYS], "readwrite");
      tx.objectStore(SNAPSHOTS).delete(SNAPSHOT_KEY);
      // Keep the non-extractable key: other account namespaces may still be
      // present in the future, and deleting it would strand their ciphertext.
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("Could not clear encrypted snapshot"));
      tx.onabort = () => reject(tx.error ?? new Error("Snapshot removal aborted"));
    });
  } finally { if (!db) ownDb.close(); }
}

async function writeClient(client: PersistedClient): Promise<void> {
  const generation = persistenceGeneration;
  if (!globalThis.crypto?.subtle) throw new Error("Web Crypto unavailable; plaintext persistence is disabled");
  const db = await openDb();
  try {
    const key = await encryptionKey(db);
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const payload = new TextEncoder().encode(serializePersistedClient(compactPersistedClient(client)));
    const ciphertext = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, payload);
    if (generation !== persistenceGeneration) return;
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(SNAPSHOTS, "readwrite");
      tx.objectStore(SNAPSHOTS).put({ iv, ciphertext } satisfies EncryptedSnapshot, SNAPSHOT_KEY);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("Encrypted cache write failed"));
      tx.onabort = () => reject(tx.error ?? new Error("Encrypted cache write aborted"));
    });
  } finally { db.close(); }
}

/** Keep the last in-process snapshot only when secure storage is unavailable. */
let memoryFallback: PersistedClient | undefined;

export const webQueryPersister: Persister = {
  persistClient: async client => {
    const compacted = compactPersistedClient(client);
    try {
      await writeClient(compacted);
      memoryFallback = undefined;
    } catch {
      // Never fall back to plaintext: keep continuity in the in-memory client only.
      memoryFallback = compacted;
    }
  },
  restoreClient: async () => {
    try { return await readClient() ?? memoryFallback; }
    catch { return memoryFallback; }
  },
  removeClient: async () => {
    memoryFallback = undefined;
    try { await removeSnapshot(); } catch { /* secure-store failure remains memory-only */ }
  },
};
