import { QueryClient } from "@tanstack/react-query";
import type { DehydrateOptions } from "@tanstack/react-query";

const DAY = 24 * 60 * 60 * 1000;
const PERSISTED_DOMAINS = new Set([
  "account", "profile", "preferences", "workspaces", "workspace", "agents", "agent",
  "artifacts", "tasks", "taskGraph", "chats", "chat", "chatMessages", "exploreAgents",
  "exploreComments", "moderationReports", "notifications", "notificationSummary",
  "qoinMemory", "qoinRetrievalTrace",
]);

const SECRET_FIELD = /^(authorization|proxy-authorization|access_token|refresh_token|id_token|token|password|passwd|secret|client_secret|api_key|private_key|cookie|set-cookie|credential|credentials|session_token)$/i;

export function containsCredential(value: unknown, depth = 0): boolean {
  if (depth > 16) return true;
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

export async function clearPrivateCache(client: QueryClient): Promise<void> {
  await client.cancelQueries();
  client.clear();
}
