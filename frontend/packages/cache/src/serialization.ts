import type { PersistedClient } from "@tanstack/react-query-persist-client";

const TYPE_TAG = "__future_cache_type";
const MAX_QUERIES = 150;
const MAX_BYTES = 2_000_000;
const LIST_LIMIT = 50;
const priorities: Record<string, number> = {
  chatMessages: 100, chat: 98, chats: 96, workspace: 94, workspaces: 92,
  agents: 90, tasks: 88, artifacts: 86, profile: 84, account: 82,
  notifications: 80, notificationSummary: 78, exploreAgents: 65,
  exploreComments: 60, moderationReports: 40, qoinMemory: 75, qoinRetrievalTrace: 50,
};

function bound(value: unknown, field = "", depth = 0): unknown {
  if (depth > 16) return null;
  if (Array.isArray(value)) {
    const limit = /^(messages|items|comments|replies|notifications|events|transitions|chats|agents|tasks|artifacts|workspaces)$/i.test(field) ? LIST_LIMIT : LIST_LIMIT;
    return value.slice(-limit).map(item => bound(item, "", depth + 1));
  }
  if (!value || typeof value !== "object" || value instanceof Date) return value;
  return Object.fromEntries(Object.entries(value as Record<string, unknown>)
    .map(([key, child]) => [key, bound(child, key, depth + 1)]));
}

export function compactPersistedClient(client: PersistedClient): PersistedClient {
  const ranked = client.clientState.queries.map((query, index) => {
    const domain = String(query.queryKey[0] ?? "");
    const next = { ...query, state: { ...query.state, data: bound(query.state.data, domain) } };
    return { index, query: next, priority: priorities[domain] ?? 10, updatedAt: query.state.dataUpdatedAt ?? 0, size: JSON.stringify(next).length * 2 };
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
  return JSON.parse(value, (_key, item: unknown) => {
    if (!item || typeof item !== "object" || Array.isArray(item)) return item;
    const tagged = item as Record<string, unknown>;
    if (tagged[TYPE_TAG] === "Date" && typeof tagged.value === "string") return new Date(tagged.value);
    if (tagged[TYPE_TAG] === "Undefined") return undefined;
    return item;
  }) as PersistedClient;
}
