import { describe, expect, it } from "vitest";
import { queryKeys, mergeById, capRecent } from "./queryKeys";
import { containsCredential, futureDehydrateOptions, clearPrivateCache } from "./queryClient";
import { QueryClient } from "@tanstack/react-query";
import { compactPersistedClient, deserializePersistedClient, serializePersistedClient } from "./serialization";

describe("Future canonical query keys", () => {
  it("scopes private data to both account and workspace", () => {
    expect(queryKeys.chats("u1", "w1")).not.toEqual(queryKeys.chats("u2", "w1"));
    expect(queryKeys.chatMessages("u1", "w1", "c1")).not.toEqual(queryKeys.chatMessages("u1", "w2", "c1"));
  });

  it("merges partial results without deleting cached rows", () => {
    const merged = mergeById([{ id: "a", value: 1 }, { id: "b", value: 2 }], [{ id: "a", value: 3 }], row => row.id);
    expect(merged).toEqual([{ id: "a", value: 3 }, { id: "b", value: 2 }]);
  });

  it("enriches cached rows when the server returns partial fields", () => {
    const merged = mergeById(
      [{ id: "a", name: "Agent A", avatar: "avatar.png", status: "ready" }],
      [{ id: "a", status: "busy" }],
      row => row.id,
    );
    expect(merged).toEqual([{ id: "a", name: "Agent A", avatar: "avatar.png", status: "busy" }]);
  });

  it("clears private memory and encrypted persistence at account boundaries", async () => {
    const client = new QueryClient();
    client.setQueryData(queryKeys.profile("u1"), { displayName: "Private user" });
    client.setQueryData(queryKeys.chats("u1", "w1"), [{ id: "c1" }]);
    let removed = 0;
    await clearPrivateCache(client, { removeClient: () => { removed += 1; } }, false);
    expect(client.getQueryCache().getAll()).toHaveLength(0);
    expect(removed).toBe(1);
  });

  it("caps recent message-like lists", () => {
    expect(capRecent(Array.from({ length: 80 }, (_, id) => id))).toHaveLength(50);
    expect(capRecent([1, 2, 3], 2)).toEqual([2, 3]);
  });
});

describe("cache serialization and security", () => {
  it("preserves Date and explicit undefined values", () => {
    const input = { createdAt: new Date("2026-12-06T00:00:00.000Z"), optional: undefined };
    const restored = deserializePersistedClient(serializePersistedClient(input as never)) as unknown as typeof input;
    expect(restored.createdAt).toEqual(input.createdAt);
    expect("optional" in restored).toBe(true);
    expect(restored.optional).toBeUndefined();
  });

  it("rejects credentials recursively", () => {
    expect(containsCredential({ nested: { refresh_token: "secret" } })).toBe(true);
    expect(containsCredential({ accessToken: "opaque-secret" })).toBe(true);
    expect(containsCredential({ authToken: "opaque-secret" })).toBe(true);
    expect(containsCredential({ firebaseToken: "opaque-secret" })).toBe(true);\n    expect(containsCredential({ firebaseIdToken: "opaque-secret" })).toBe(true);\n    expect(containsCredential({ providerApiKey: "opaque-secret" })).toBe(true);\n    expect(containsCredential({ sessionTokenValue: "opaque-secret" })).toBe(true);\n    expect(containsCredential({ nested: { authorizationHeader: "opaque-secret" } })).toBe(true);\n    expect(containsCredential({ publicSessionCount: 4 })).toBe(true);
    expect(containsCredential("Bearer abc123")).toBe(true);
    expect(containsCredential("eyJhbGci.eyJzdWI.signature")).toBe(true);
    expect(containsCredential({ profile: { display_name: "Future" } })).toBe(false);
  });

  it("persists only successful allowlisted, credential-free queries and never mutations", () => {
    const predicate = futureDehydrateOptions.shouldDehydrateQuery!;
    const base = { queryKey: queryKeys.profile("u1"), state: { status: "success", data: { display_name: "A" } } } as never;
    expect(predicate(base)).toBe(true);
    expect(predicate({ ...base, state: { status: "error", data: { display_name: "A" } } } as never)).toBe(false);
    expect(predicate({ ...base, state: { status: "success", data: { access_token: "secret" } } } as never)).toBe(false);
    expect(futureDehydrateOptions.shouldDehydrateMutation!({} as never)).toBe(false);
  });



  it("trims nested lists and respects the serialized snapshot budget", () => {
    const long = "x".repeat(500_000);
    const compacted = compactPersistedClient({
      timestamp: Date.now(), buster: "test",
      clientState: { mutations: [], queries: [
        { queryKey: ["chat", "u1", "w1", "c1"], state: { data: { messages: Array.from({ length: 75 }, (_, id) => ({ id, content: "short" })) } } },
        { queryKey: ["artifacts", "u1", "w1", "large"], state: { data: { description: long } } },
        { queryKey: ["artifacts", "u1", "w1", "large-2"], state: { data: { description: long } } },
      ] },
    } as never);
    const messages = compacted.clientState.queries.find(query => query.queryKey[0] === "chat")?.state.data as { messages: unknown[] };
    expect(messages.messages).toHaveLength(50);
    const estimatedBytes = compacted.clientState.queries.reduce((sum, query) => sum + new TextEncoder().encode(JSON.stringify(query)).byteLength, 0);
    expect(estimatedBytes).toBeLessThanOrEqual(2_000_000);
  });

  it("enforces the byte budget for multi-byte Unicode payloads", () => {
    const emojiPayload = "🚀".repeat(510_000);
    const compacted = compactPersistedClient({
      timestamp: Date.now(), buster: "test",
      clientState: { mutations: [], queries: [{
        queryKey: ["artifacts", "u1", "w1", "unicode"],
        state: { data: { description: emojiPayload } },
      }] },
    } as never);
    expect(compacted.clientState.queries).toHaveLength(0);
  });

  it("preserves full numeric Qoin vectors while trimming record lists", () => {
    const vector = Array.from({ length: 128 }, (_, index) => index / 128);
    const compacted = compactPersistedClient({
      timestamp: Date.now(), buster: "test",
      clientState: { mutations: [], queries: [{
        queryKey: ["qoinVector", "u1", "w1", "BTCUSDT"],
        state: { data: { vector, messages: Array.from({ length: 70 }, (_, id) => ({ id })) } },
      }] },
    } as never);
    const data = compacted.clientState.queries[0].state.data as { vector: number[]; messages: unknown[] };
    expect(data.vector).toEqual(vector);
    expect(data.messages).toHaveLength(50);
  });

  it("omits binary media and oversized content from durable snapshots", () => {
    const compacted = compactPersistedClient({
      timestamp: Date.now(), buster: "test",
      clientState: { mutations: [], queries: [{
        queryKey: ["artifacts", "u1", "w1"],
        state: { data: { attachment: { base64: "A".repeat(5000) }, content: "x".repeat(70_000), preview_url: "https://cdn.example/preview.png" } },
      }] },
    } as never);
    const data = compacted.clientState.queries[0].state.data as Record<string, unknown>;
    expect(data.attachment).toBeUndefined();
    expect(data.content).toBeUndefined();
    expect(data.preview_url).toBe("https://cdn.example/preview.png");
  });

  it("bounds persisted snapshots to at most 150 queries", () => {
    const queries = Array.from({ length: 180 }, (_, index) => ({
      queryKey: ["chats", "u1", `w${index}`],
      state: { data: [{ id: String(index) }], dataUpdatedAt: index },
    }));
    const compacted = compactPersistedClient({
      timestamp: Date.now(), buster: "test",
      clientState: { queries, mutations: [] },
    } as never);
    expect(compacted.clientState.queries.length).toBeLessThanOrEqual(150);
  });
});
