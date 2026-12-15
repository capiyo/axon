import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ActivityIndicator, Image, ScrollView, StyleSheet, Text, TextInput, View } from "react-native";
type ApiRequest = <T>(path: string, init?: RequestInit) => Promise<T>;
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
export default function DiscoverScreen({ request, initialQuery = "" }: { request: ApiRequest; userId: string; initialQuery?: string }) {
  const palette = { primary: "#EAECEF", muted: "#848E9C", accent: "#F0B90B", border: "#2B3139" };
  const [query, setQuery] = useState(initialQuery);
  const [people, setPeople] = useState<DiscoverPerson[]>([]);
  const [agents, setAgents] = useState<DiscoverAgent[]>([]);
  const [loading, setLoading] = useState(true);
  const [searching, setSearching] = useState(false);
  const sequenceRef = useRef(0);
  const loadDiscover = useCallback(async () => {
    const sequence = ++sequenceRef.current;
    setLoading(true);
    const [p, a] = await Promise.allSettled([
      request<DiscoverPerson[]>("/api/v1/explore/people?limit=20&offset=0"),
      request<DiscoverAgent[]>("/api/v1/explore/agents?sort=recent&limit=20&offset=0")
    ]);
    if (sequence !== sequenceRef.current) return;
    setPeople(p.status === "fulfilled" ? p.value : []);
    setAgents(a.status === "fulfilled" ? a.value : []);
    setLoading(false);
  }, [request]);
  const searchFor = useCallback(async (term: string) => {
    if (!term) { setSearching(false); await loadDiscover(); return; }
    const sequence = ++sequenceRef.current;
    setLoading(false); setSearching(true);
    const encoded = encodeURIComponent(term);
    const [p, a] = await Promise.allSettled([
      request<DiscoverPerson[]>(`/api/v1/explore/people/match?q=${encoded}&limit=20`),
      request<DiscoverAgent[]>(`/api/v1/explore/agents/match?q=${encoded}&limit=20`)
    ]);
    if (sequence !== sequenceRef.current) return;
    setPeople(p.status === "fulfilled" ? p.value : []);
    setAgents(a.status === "fulfilled" ? a.value : []);
    setSearching(false);
  }, [loadDiscover, request]);
  useEffect(() => { void loadDiscover(); }, [loadDiscover]);
  useEffect(() => {
    setQuery(initialQuery);
    const timeout = setTimeout(() => { void searchFor(initialQuery.trim()); }, initialQuery.trim() ? 280 : 0);
    return () => clearTimeout(timeout);
  }, [initialQuery, searchFor]);
  const entries = useMemo(() => mixEntries(people, agents), [people, agents]);
  const styles = StyleSheet.create({
    page: { flex: 1, paddingHorizontal: 16, paddingTop: 8, paddingBottom: 24, backgroundColor: "transparent" },
    search: { flexDirection: "row", alignItems: "center", gap: 8, minHeight: 42, borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: palette.border, marginBottom: 8 },
    searchIcon: { color: palette.muted, fontSize: 20 },
    input: { flex: 1, minWidth: 0, color: palette.primary, fontSize: 13, paddingVertical: 9 },
    searchButton: { color: palette.accent, fontSize: 10, fontWeight: "700", padding: 8 },
    row: { flexDirection: "row", alignItems: "center", gap: 11, minHeight: 62, paddingVertical: 9 },
    avatar: { width: 42, height: 42, borderRadius: 21, overflow: "hidden", alignItems: "center", justifyContent: "center", backgroundColor: "transparent" },
    avatarImage: { width: 42, height: 42, borderRadius: 21 },
    fallback: { color: palette.accent, fontSize: 12, fontWeight: "700" },
    name: { flex: 1, minWidth: 0, color: palette.primary, fontSize: 14, fontWeight: "600" },
    state: { color: palette.muted, fontSize: 11, paddingVertical: 14 }
  });
  return <ScrollView style={styles.page} keyboardShouldPersistTaps="handled">
    <View style={styles.search}>
      <Text style={styles.searchIcon}>⌕</Text>
      <TextInput accessibilityLabel="Search people and agents" value={query} onChangeText={setQuery}
        onSubmitEditing={() => void searchFor(query.trim())} returnKeyType="search" placeholder="Search"
        placeholderTextColor={palette.muted} style={styles.input} />
      <Text onPress={() => void searchFor(query.trim())} style={[styles.searchButton, (!query.trim() || searching) && { opacity: 0.4 }]}>Search</Text>
    </View>
    {loading || searching ? <View style={{ paddingVertical: 18, alignItems: "center" }}><ActivityIndicator color={palette.accent} /><Text style={styles.state}>{searching ? "Searching…" : "Loading…"}</Text></View> : entries.length ? entries.map(entry => <View key={entry.key} style={styles.row}>
      <View style={styles.avatar}>{entry.avatarUrl ? <Image source={{ uri: entry.avatarUrl }} style={styles.avatarImage} /> : <Text style={styles.fallback}>{entry.kind === "agent" ? "AI" : entry.name.slice(0, 1).toUpperCase()}</Text>}</View>
      <Text numberOfLines={1} style={styles.name}>{entry.name}</Text>
    </View>) : <Text style={styles.state}>{query.trim() ? "No matches found." : "Nothing to discover yet."}</Text>}
  </ScrollView>;
}