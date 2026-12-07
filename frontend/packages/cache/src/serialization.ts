import type { PersistedClient } from "@tanstack/query-persist-client-core";

const TYPE_TAG = "__future_cache_type";
const MAX_QUERIES = 150;
const MAX_BYTES = 2_000_000;
const LIST_LIMIT = 50;
const HIGH_VOLUME_LIST = /^(messages|chatMessages|items|comments|exploreComments|replies|notifications|events|transitions|chats|agents|exploreAgents|tasks|artifacts|workspaces|memories|documents|history|posts|votes|voters|followers|following|fixtures|channels|memberships|sessions|conversations|entries|logs|nodes|task_nodes|search_results|moderationReports)$/i;
const priorities: Record<string, number> = {
  chatMessages: 100, chat: 98, chats: 96, workspace: 94, workspaces: 92,
  agents: 90, tasks: 88, artifacts: 86, profile: 84, account: 82,
  notifications: 80, notificationSummary: 78, qoinVector: 76, exploreAgents: 65,
  exploreComments: 60, exploreAgent: 67, moderationReports: 40, qoinMemory: 75, qoinRetrievalTrace: 50, qoinIndexStatus: 45,
};

function utf8ByteLength(value: string): number {
  let bytes = 0;
  for (let index = 0; index < value.length; index += 1) {
    const code = value.charCodeAt(index);
    if (code <= 0x7f) bytes += 1;
    else if (code <= 0x7ff) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && index + 1 < value.length) {
      const next = value.charCodeAt(index + 1);
      if (next >= 0xdc00 && next <= 0xdfff) { bytes += 4; index += 1; }
      else bytes += 3;
    } else bytes += 3;
  }
  return bytes;
}

function bound(value: unknown, field = "", depth = 0): unknown {
  if (depth > 16) return null;
  if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) return undefined;
  if (typeof Blob !== "undefined" && value instanceof Blob) return undefined;
  if (typeof value === "string") {
    if (/^data:(image|video|audio)\//i.test(value)) return undefined;
    if (/(base64|binary|blob|bytes|data_uri|inline_data|raw_data|file_content|image_data|video_data|attachment_data)/i.test(field) && value.length > 1024) return undefined;
    if (/^(content|payload_json|text)$/i.test(field) && value.length > 64 * 1024) return undefined;
    return value;
  }
  if (Array.isArray(value)) {
    // Preserve model vectors and numeric matrices exactly; list retention is for
    // record collections such as messages, comments and notifications.
    if (value.length > 0 && value.every(item => typeof item === "number" && Number.isFinite(item))) return value;
    const bounded = HIGH_VOLUME_LIST.test(field) ? value.slice(-LIST_LIMIT) : value;
    return bounded.map(item => bound(item, "", depth + 1)).filter(item => item !== undefined);
  }
  if (!value || typeof value !== "object" || value instanceof Date) return value;
  const originalEntries = Object.entries(value as Record<string, unknown>);
  const entries = originalEntries
    .filter(([key, child]) => !/(base64|binary|blob|bytes|data_uri|inline_data|raw_data|file_content|image_data|video_data|attachment_data)/i.test(key) || typeof child !== "string" || child.length <= 1024)
    .map(([key, child]) => [key, bound(child, key, depth + 1)] as const)
    .filter((entry): entry is readonly [string, unknown] => entry[1] !== undefined);
  // If an attachment wrapper contained only stripped binary fields, omit the
  // wrapper too instead of persisting an empty object that looks like metadata.
  if (originalEntries.length > 0 && entries.length === 0) return undefined;
  return Object.fromEntries(entries);
}

export function compactPersistedClient(client: PersistedClient): PersistedClient {
  const ranked = client.clientState.queries.map((query, index) => {
    const domain = String(query.queryKey[0] ?? "");
    // Persisted snapshots are displayable offline, but must never be treated
    // as authoritative after a reload. Force an HTTP refresh on hydration.
    const next = { ...query, state: { ...query.state, data: bound(query.state.data, domain), dataUpdatedAt: 0 } };
    return { index, query: next, priority: priorities[domain] ?? 10, updatedAt: query.state.dataUpdatedAt ?? 0, size: utf8ByteLength(JSON.stringify(next)) };
  }).sort((a, b) => b.priority - a.priority || b.updatedAt - a.updatedAt);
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
    // Returning undefined from JSON.parse's reviver deletes the object key.
    // Restore a sentinel first, then assign an explicit undefined value below.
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
