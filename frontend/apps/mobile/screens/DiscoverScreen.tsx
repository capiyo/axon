import { useCallback, useEffect, useMemo, useState } from "react";
import { ActivityIndicator, Image, ScrollView, StyleSheet, Text, View } from "react-native";
type ApiRequest = <T>(path: string, init?: RequestInit) => Promise<T>;
async function requestWithRetry<T>(request: ApiRequest, path: string): Promise<T> {
  let lastError: unknown;
  for (let attempt = 0; attempt < 3; attempt += 1) {
    try { return await request<T>(path); }
    catch (error) {
      lastError = error;
      if (attempt < 2) await new Promise(resolve => setTimeout(resolve, 400 * (attempt + 1)));
    }
  }
  throw lastError;
}
type DiscoverPerson = { id: string; display_name: string; avatar_url?: string | null };
type DiscoverAgent = { id: string; title: string };
type Entry = { key: string; name: string; avatarUrl: string | null; kind: "person" | "agent" };
function mixEntries(people: DiscoverPerson[], agents: DiscoverAgent[]): Entry[] {
  const rows: Entry[] = [];
  for (let i = 0; i < Math.max(people.length, agents.length); i += 1) {
    const person = people[i], agent = agents[i];
    if (person) rows.push({ key: `person:${person.id}`, name: person.display_name, avatarUrl: person.avatar_url ?? null, kind: "person" });
    if (agent) rows.push({ key: `agent:${agent.id}`, name: agent.title, avatarUrl: null, kind: "agent" });
  }
  return rows;
}
export default function DiscoverScreen({ request }: { request: ApiRequest }) {
  const palette = { primary: "#EAECEF", muted: "#848E9C", accent: "#F0B90B" };
  const [people, setPeople] = useState<DiscoverPerson[]>([]);
  const [agents, setAgents] = useState<DiscoverAgent[]>([]);
  const [loading, setLoading] = useState(true);
  const [loadFailed, setLoadFailed] = useState(false);
  const loadDiscover = useCallback(async () => {
    setLoading(true);
    const [p, a] = await Promise.allSettled([
      requestWithRetry<DiscoverPerson[]>(request, "/api/v1/explore/people?limit=20&offset=0"),
      requestWithRetry<DiscoverAgent[]>(request, "/api/v1/explore/agents?sort=recent&limit=20&offset=0")
    ]);
    setPeople(p.status === "fulfilled" ? p.value : []);
    setAgents(a.status === "fulfilled" ? a.value : []);
    setLoadFailed(p.status === "rejected" || a.status === "rejected");
    setLoading(false);
  }, [request]);
  useEffect(() => { void loadDiscover(); }, [loadDiscover]);
  const entries = useMemo(() => mixEntries(people, agents), [people, agents]);
  const styles = StyleSheet.create({
    page: { flex: 1, paddingHorizontal: 16, paddingTop: 0, paddingBottom: 24, backgroundColor: "transparent" },
    row: { flexDirection: "row", alignItems: "center", gap: 11, minHeight: 62, paddingVertical: 9 },
    avatar: { width: 42, height: 42, borderRadius: 21, overflow: "hidden", alignItems: "center", justifyContent: "center", backgroundColor: "transparent" },
    avatarImage: { width: 42, height: 42, borderRadius: 21 },
    fallback: { color: palette.accent, fontSize: 12, fontWeight: "700" },
    name: { flex: 1, minWidth: 0, color: palette.primary, fontSize: 14, fontWeight: "600" },
    state: { color: palette.muted, fontSize: 11, paddingVertical: 14 }
  });
  return <ScrollView style={styles.page} keyboardShouldPersistTaps="handled">
    {loading ? <View style={{ paddingVertical: 18, alignItems: "center" }}><ActivityIndicator color={palette.accent} /><Text style={styles.state}>Loading…</Text></View> : entries.length ? entries.map(entry => <View key={entry.key} style={styles.row}>
      <View style={styles.avatar}>{entry.avatarUrl ? <Image source={{ uri: entry.avatarUrl }} style={styles.avatarImage} /> : <Text style={styles.fallback}>{entry.kind === "agent" ? "AI" : entry.name.slice(0, 1).toUpperCase()}</Text>}</View>
      <Text numberOfLines={1} style={styles.name}>{entry.name}</Text>
    </View>) : loadFailed ? null : <Text style={styles.state}>Nothing to discover yet.</Text>}
  </ScrollView>;
}