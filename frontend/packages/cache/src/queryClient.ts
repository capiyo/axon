import { QueryClient } from "@tanstack/react-query";
import type { DehydrateOptions } from "@tanstack/react-query";

const DAY = 24 * 60 * 60 * 1000;
const PERSISTED_DOMAINS = new Set([
  "account", "profile", "preferences", "workspaces", "workspace", "agents", "agent",
  "artifacts", "tasks", "taskGraph", "chats", "chat", "chatMessages", "exploreAgents",
  "exploreComments", "exploreAgent", "moderationReports", "notifications", "notificationSummary",
  "qoinVector", "qoinMemory", "qoinRetrievalTrace", "qoinIndexStatus",
]);

// Match credential-bearing field names, including compound camelCase/snake_case\n// variants such as firebaseIdToken, providerApiKey, sessionTokenValue and\n// authorizationHeader. This is deliberately conservative: false positives\n// only reduce cache coverage; false negatives can persist private credentials.\nconst SECRET_FIELD = /(^|[_-])auth|session|token|password|passwd|secret|credential|authorization|api.?key|access.?key|private.?key|cookie|bearer|jwt/i;
const CREDENTIAL_STRING = /^(?:Bearer\s+\S+|eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+|gh[pousr]_[A-Za-z0-9_]{20,})$/i;

export function containsCredential(value: unknown, depth = 0): boolean {
  if (depth > 16) return true;
  if (typeof value === "string") return CREDENTIAL_STRING.test(value);
  if (value === null || typeof value !== "object") return false;
  if (Array.isArray(value)) return value.some(item => containsCredential(item, depth + 1));
  return Object.entries(value as Record<string, unknown>).some(([key, child]) => SECRET_FIELD.test(key) || containsCredential(child, depth + 1));
}

export const futureDehydrateOptions: DehydrateOptions = {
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

/** Create exactly one instance per application runtime. */
export function createFutureQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: 5 * 60 * 1000,
        gcTime: DAY,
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

export const futureQueryClient = createFutureQueryClient();

export interface CachePersisterBoundary {
  removeClient?: () => PromiseLike<void> | void;
}

const BOUNDARY_CHANNEL = "future-private-cache-boundary";

export function subscribeToCacheBoundary(client: QueryClient, persister: CachePersisterBoundary): () => void {
  if (typeof BroadcastChannel === "undefined") return () => undefined;
  const channel = new BroadcastChannel(BOUNDARY_CHANNEL);
  channel.onmessage = event => {
    if (event.data?.type === "clear-private-cache") void clearPrivateCache(client, persister, false);
  };
  return () => channel.close();
}

/** Clear memory and encrypted persistence; broadcast logout/account changes to sibling tabs. */
export async function clearPrivateCache(client: QueryClient, persister?: CachePersisterBoundary, broadcast = true): Promise<void> {
  await client.cancelQueries();
  client.clear();
  await persister?.removeClient?.();
  if (broadcast && typeof BroadcastChannel !== "undefined") {
    const channel = new BroadcastChannel(BOUNDARY_CHANNEL);
    channel.postMessage({ type: "clear-private-cache", occurredAt: Date.now() });
    channel.close();
  }
}
