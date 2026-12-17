import { QueryClient } from "@tanstack/react-query";
import type { DehydrateOptions } from "@tanstack/react-query";

const DAY = 24 * 60 * 60 * 1000;

function keepPreviousData<T>(previousData: T | undefined): T | undefined {
  return previousData;
}
const PERSISTED_DOMAINS = new Set([
  "account", "profile", "preferences", "workspaces", "workspace", "agents", "agent",
  "artifacts", "tasks", "taskGraph", "chats", "chat", "chatMessages", "exploreAgents",
  "exploreComments", "exploreAgent", "moderationReports", "notifications", "notificationSummary",
  "qoinVector", "qoinMemory", "qoinRetrievalTrace", "qoinIndexStatus",
]);

// Match credential-bearing field names, including compound camelCase/snake_case
// variants such as firebaseIdToken, providerApiKey, sessionTokenValue and
// authorizationHeader. This is deliberately conservative: false positives
// only reduce cache coverage; false negatives can persist private credentials.
const SECRET_FIELD = /(^auth$|(^|[_-])auth[_-]?(token|header|secret|credential)|session[_-]?(token|secret|credential|cookie)|token|password|passwd|secret|credential|authorization|api.?key|access.?key|private.?key|cookie|bearer|jwt)/i;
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
        retryDelay: attempt => Math.min(1000 * 2 ** attempt, 3000),
        refetchOnWindowFocus: false,
        refetchOnReconnect: true,
        placeholderData: keepPreviousData,
      },
      mutations: { networkMode: "offlineFirst" },
    },
  });
}

export const futureQueryClient = createFutureQueryClient();

/**
 * Keep server-backed cache domains coherent after successful API mutations.
 * The same route policy is used by web and native clients so a mutation from
 * either surface invalidates every affected view before stale data is reused.
 */
export function invalidateCachesForMutation(client: QueryClient, path: string, method: string): void {
  if (!method || /^(GET|HEAD|OPTIONS)$/i.test(method)) return;
  const pathname = path.split("?")[0].replace(/^https?:\/\/[^/]+/i, "");
  const segments = pathname.split("/").filter(Boolean);
  const apiIndex = segments.indexOf("api");
  const route = apiIndex >= 0 ? segments.slice(apiIndex + 2) : segments;
  const [root, workspaceId, resource, resourceId, child] = route;
  const prefixes: string[][] = [];

  if (root === "notifications") {
    prefixes.push(["notifications"], ["notificationSummary"]);
  } else if (root === "explore") {
    prefixes.push(["exploreAgents"], ["exploreAgent"], ["exploreComments"], ["moderationReports"]);
  } else if (root === "workspaces") {
    if (!workspaceId || route.length === 1) {
      prefixes.push(["workspaces"]);
    } else if (resource === "agents") {
      prefixes.push(["agents"], ["agent"], ["workspaces"]);
      if (route.some(part => part.startsWith("memory"))) prefixes.push(["qoinMemory"], ["qoinRetrievalTrace"], ["qoinIndexStatus"]);
    } else if (resource === "artifacts") {
      prefixes.push(["artifacts"], ["tasks"], ["taskGraph"]);
    } else if (resource === "tasks") {
      prefixes.push(["tasks"], ["taskGraph"], ["artifacts"]);
    } else if (resource === "chats") {
      prefixes.push(["chats"], ["chat"], ["chatMessages"], ["qoinMemory"], ["qoinRetrievalTrace"], ["qoinIndexStatus"]);
      if (resourceId && child === "messages") prefixes.push(["tasks"], ["taskGraph"], ["artifacts"]);
    }
  } else if (root === "tasks") {
    prefixes.push(["tasks"], ["taskGraph"], ["artifacts"], ["chats"], ["chat"], ["chatMessages"]);
  } else if (root === "agents" && route.some(part => part.startsWith("memory"))) {
    prefixes.push(["agents"], ["qoinMemory"], ["qoinRetrievalTrace"], ["qoinIndexStatus"]);
  }

  for (const queryKey of prefixes) void client.invalidateQueries({ queryKey });
}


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
