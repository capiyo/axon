/** Canonical, typed query keys shared by Future web, mobile and desktop. */
export const queryKeys = {
  account: (userId: string) => ["account", userId] as const,
  profile: (userId: string) => ["profile", userId] as const,
  preferences: (userId: string) => ["preferences", userId] as const,
  workspaces: (userId: string) => ["workspaces", userId] as const,
  workspace: (userId: string, workspaceId: string) => ["workspace", userId, workspaceId] as const,
  agents: (userId: string, workspaceId: string) => ["agents", userId, workspaceId] as const,
  agent: (userId: string, workspaceId: string, agentId: string) => ["agent", userId, workspaceId, agentId] as const,
  artifacts: (userId: string, workspaceId: string) => ["artifacts", userId, workspaceId] as const,
  tasks: (userId: string, workspaceId: string) => ["tasks", userId, workspaceId] as const,
  taskGraph: (userId: string, workspaceId: string, taskId: string) => ["taskGraph", userId, workspaceId, taskId] as const,
  chats: (userId: string, workspaceId: string) => ["chats", userId, workspaceId] as const,
  chat: (userId: string, workspaceId: string, chatId: string) => ["chat", userId, workspaceId, chatId] as const,
  chatMessages: (userId: string, workspaceId: string, chatId: string) => ["chatMessages", userId, workspaceId, chatId] as const,
  exploreAgents: (userId: string, sort: string) => ["exploreAgents", userId, sort] as const,
  exploreAgent: (userId: string, listingId: string) => ["exploreAgent", userId, listingId] as const,
  exploreComments: (userId: string, listingId: string) => ["exploreComments", userId, listingId] as const,
  moderationReports: (userId: string, listingId: string) => ["moderationReports", userId, listingId] as const,
  notifications: (userId: string) => ["notifications", userId] as const,
  notificationSummary: (userId: string) => ["notificationSummary", userId] as const,
  qoinVector: (userId: string, workspaceId: string, symbol: string) => ["qoinVector", userId, workspaceId, symbol] as const,
  qoinMemory: (userId: string, workspaceId: string, chatId: string) => ["qoinMemory", userId, workspaceId, chatId] as const,
  qoinRetrievalTrace: (userId: string, workspaceId: string, chatId: string) => ["qoinRetrievalTrace", userId, workspaceId, chatId] as const,
  qoinIndexStatus: (userId: string, workspaceId: string, chatId: string, recordId: string) => ["qoinIndexStatus", userId, workspaceId, chatId, recordId] as const,
} as const;

export type FutureQueryKeys = typeof queryKeys;

/** Stable merge that never drops cached rows omitted by a partial response. */
export function mergeById<T>(cached: readonly T[] | undefined, incoming: readonly T[], getId: (value: T) => string | number | null | undefined): T[] {
  const values = new Map<string, T>();
  for (const item of cached ?? []) {
    const id = getId(item);
    values.set(id == null ? `cached:${values.size}` : String(id), item);
  }
  for (const item of incoming) {
    const id = getId(item);
    const key = id == null ? `incoming:${values.size}` : String(id);
    const previous = values.get(key);
    // Partial server responses enrich existing rows instead of erasing fields
    // that were populated by an earlier, more complete response.
    const merged = previous && typeof previous === "object" && typeof item === "object"
      ? { ...(previous as Record<string, unknown>), ...(item as Record<string, unknown>) } as T
      : item;
    values.set(key, merged);
  }
  return [...values.values()];
}

export function capRecent<T>(items: readonly T[], limit = 50): T[] {
  return items.slice(-Math.max(0, Math.floor(limit)));
}
