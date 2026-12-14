import { useCallback, useEffect, useRef, useState } from "react";
import { ActivityIndicator, Image, Pressable, ScrollView, StyleSheet, Text, TextInput, View } from "react-native";
import { useFutureTheme } from "../theme-provider";

type ApiRequest = <T>(path: string, init?: RequestInit) => Promise<T>;
type DiscoverPerson = {
  id: string; display_name: string; headline?: string | null; bio?: string | null;
  avatar_url?: string | null; skills: string[]; services: string[];
  location?: string | null; follower_count: number; is_following: boolean;
};
type DiscoverAgent = {
  id: string; agent_id: string; title: string; provider: string;
  description: string; category: string; is_following: boolean;
};
export default function DiscoverScreen({ request, initialQuery = "" }: { request: ApiRequest; userId: string; initialQuery?: string }) {
  const { theme } = useFutureTheme();
  const [query, setQuery] = useState(initialQuery);
  const [people, setPeople] = useState<DiscoverPerson[]>([]);
  const [agents, setAgents] = useState<DiscoverAgent[]>([]);
  const [loading, setLoading] = useState(true);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState("");
  const [hasSearched, setHasSearched] = useState(false);
  const [pendingPeople, setPendingPeople] = useState<Set<string>>(() => new Set());
  const [pendingAgents, setPendingAgents] = useState<Set<string>>(() => new Set());
  const requestSequence = useRef(0);

  const loadDiscover = useCallback(async () => {
    const sequence = ++requestSequence.current;
    setLoading(true); setError(""); setPeople([]); setAgents([]);
    const [peopleResult, agentsResult] = await Promise.allSettled([
      request<DiscoverPerson[]>("/api/v1/explore/people?limit=20&offset=0"),
      request<DiscoverAgent[]>("/api/v1/explore/agents?sort=recent&limit=20&offset=0")
    ]);
    if (sequence !== requestSequence.current) return;
    if (peopleResult.status === "fulfilled") setPeople(peopleResult.value);
    if (agentsResult.status === "fulfilled") setAgents(agentsResult.value);
    if (peopleResult.status === "rejected" || agentsResult.status === "rejected") setError("Some Discover results could not load. Check your connection and retry.");
    setLoading(false);
  }, [request]);
  useEffect(() => { void loadDiscover(); }, [loadDiscover]);

  const searchFor = useCallback(async (term: string) => {
    const sequence = ++requestSequence.current;
    if (!term) { setHasSearched(false); setSearching(false); await loadDiscover(); return; }
    setLoading(false);
    setPeople([]); setAgents([]);
    setSearching(true); setError(""); setHasSearched(true);
    const encoded = encodeURIComponent(term);
    const [peopleResult, agentsResult] = await Promise.allSettled([
      request<DiscoverPerson[]>(`/api/v1/explore/people/match?q=${encoded}&limit=20`),
      request<DiscoverAgent[]>(`/api/v1/explore/agents/match?q=${encoded}&limit=20`)
    ]);
    if (sequence !== requestSequence.current) return;
    if (peopleResult.status === "fulfilled") setPeople(peopleResult.value);
    if (agentsResult.status === "fulfilled") setAgents(agentsResult.value);
    if (peopleResult.status === "rejected" || agentsResult.status === "rejected") setError("Some search results could not load. Please retry.");
    setSearching(false);
  }, [loadDiscover, request]);
  const runSearch = useCallback(() => { void searchFor(query.trim()); }, [query, searchFor]);
  useEffect(() => {
    const term = initialQuery.trim();
    setQuery(initialQuery);
    const timeout = setTimeout(() => { void searchFor(term); }, term ? 280 : 0);
    return () => clearTimeout(timeout);
  }, [initialQuery, searchFor]);

  const togglePerson = useCallback(async (person: DiscoverPerson) => {
    const previous = person.is_following;
    setPendingPeople(items => new Set(items).add(person.id));
    setPeople(items => items.map(item => item.id === person.id ? { ...item, is_following: !previous, follower_count: Math.max(0, item.follower_count + (previous ? -1 : 1)) } : item));
    try {
      const result = await request<{ following: boolean }>(`/api/v1/explore/people/${person.id}/follow`, { method: "POST" });
      setPeople(items => items.map(item => item.id === person.id ? { ...item, is_following: result.following } : item));
    } catch {
      setPeople(items => items.map(item => item.id === person.id ? { ...item, is_following: previous, follower_count: Math.max(0, item.follower_count + (previous ? 1 : -1)) } : item));
      setError("Could not update this connection. Please try again.");
    } finally {
      setPendingPeople(items => { const next = new Set(items); next.delete(person.id); return next; });
    }
  }, [request]);

  const toggleAgent = useCallback(async (agent: DiscoverAgent) => {
    const previous = agent.is_following;
    setPendingAgents(items => new Set(items).add(agent.id));
    setAgents(items => items.map(item => item.id === agent.id ? { ...item, is_following: !previous } : item));
    try {
      const result = await request<{ following: boolean }>(`/api/v1/explore/agents/${agent.id}/follow`, { method: "POST" });
      setAgents(items => items.map(item => item.id === agent.id ? { ...item, is_following: result.following } : item));
    } catch {
      setAgents(items => items.map(item => item.id === agent.id ? { ...item, is_following: previous } : item));
      setError("Could not update this follow. Please try again.");
    } finally {
      setPendingAgents(items => { const next = new Set(items); next.delete(agent.id); return next; });
    }
  }, [request]);

  const styles = StyleSheet.create({
    page: { flex: 1, paddingHorizontal: 16, paddingTop: 14, paddingBottom: 24, backgroundColor: "transparent" },
    heading: { color: theme.color.text, fontSize: 20, fontWeight: "700", fontFamily: "DMSans_700Bold", lineHeight: 25 },
    eyebrow: { color: theme.color.textMuted, fontSize: 9, letterSpacing: 1.2, fontWeight: "700", fontFamily: "DMSans_700Bold", marginBottom: 5 },
    subheading: { color: theme.color.textMuted, fontSize: 11, fontFamily: "DMSans_400Regular", marginTop: 4, marginBottom: 14 },
    search: { flexDirection: "row", alignItems: "center", gap: 8, minHeight: 42, borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: theme.color.border, marginBottom: 20 },
    searchIcon: { color: theme.color.textMuted, fontSize: 20, fontFamily: "DMSans_400Regular" },
    input: { flex: 1, minWidth: 0, color: theme.color.text, fontSize: 12, fontFamily: "DMSans_400Regular", paddingVertical: 9 },
    searchButton: { color: theme.color.accent, fontSize: 10, fontWeight: "700", fontFamily: "DMSans_700Bold", padding: 8 },
    section: { marginBottom: 22 },
    sectionHeading: { color: theme.color.text, fontSize: 13, fontWeight: "700", fontFamily: "DMSans_700Bold", marginBottom: 8 },
    card: { flexDirection: "row", alignItems: "center", gap: 10, paddingVertical: 9 },
    avatar: { width: 34, height: 34, borderRadius: 17, overflow: "hidden", alignItems: "center", justifyContent: "center", backgroundColor: "transparent" },
    avatarImage: { width: 34, height: 34, borderRadius: 17 },
    avatarText: { color: theme.color.accent, fontSize: 11, fontWeight: "700", fontFamily: "DMSans_700Bold" },
    copy: { flex: 1, minWidth: 0, gap: 2 },
    title: { color: theme.color.text, fontSize: 14, fontWeight: "700", fontFamily: "DMSans_700Bold" },
    description: { color: theme.color.textMuted, fontSize: 10, lineHeight: 14, fontFamily: "DMSans_400Regular" },
    meta: { color: theme.color.textSubtle, fontSize: 8, fontFamily: "DMSans_400Regular" },
    action: { color: theme.color.accent, fontSize: 9, fontWeight: "700", fontFamily: "DMSans_700Bold", paddingVertical: 7, paddingLeft: 4 },
    state: { color: theme.color.textMuted, fontSize: 11, paddingVertical: 14, fontFamily: "DMSans_400Regular" },
    emptyTitle: { color: theme.color.text, fontSize: 13, fontWeight: "700", fontFamily: "DMSans_700Bold" },
    error: { color: theme.color.danger, fontSize: 10, paddingVertical: 8, fontFamily: "DMSans_400Regular", flexShrink: 1 },
    errorRow: { flexDirection: "row", alignItems: "center", gap: 8, paddingVertical: 6 }
  });

  return (
    <ScrollView style={styles.page} keyboardShouldPersistTaps="handled">
      <Text style={styles.eyebrow}>EXPLORE FUTURE</Text>
      <Text style={styles.heading}>{hasSearched ? `Results for “${query.trim()}”` : "Discover"}</Text>
      <Text style={styles.subheading}>Find people, skills and published AI agents.</Text>
      <View style={styles.search}>
        <Text style={styles.searchIcon}>⌕</Text>
        <TextInput
          accessibilityLabel="Search people, skills and agents"
          value={query}
          onChangeText={setQuery}
          onSubmitEditing={() => void runSearch()}
          returnKeyType="search"
          placeholder="Search people, skills or agents"
          placeholderTextColor={theme.color.textSubtle}
          style={styles.input}
        />
        <Pressable accessibilityRole="button" accessibilityLabel="Search Discover" disabled={searching || !query.trim()} onPress={() => void runSearch()}>
          <Text style={[styles.searchButton, (!query.trim() || searching) && { opacity: 0.4 }]}>{searching ? "…" : "Search"}</Text>
        </Pressable>
      </View>
      {error ? <View style={styles.errorRow}><Text accessibilityRole="alert" style={styles.error}>{error}</Text><Pressable accessibilityRole="button" accessibilityLabel="Retry Discover" onPress={() => void (hasSearched ? runSearch() : loadDiscover())}><Text style={styles.action}>Retry</Text></Pressable></View> : null}
      {loading || searching ? <View style={{ paddingVertical: 18, alignItems: "center" }}><ActivityIndicator color={theme.color.accent} /><Text style={styles.state}>{searching ? "Searching Future…" : "Loading Discover…"}</Text></View> : null}
      {!loading && !searching && people.length > 0 ? <View style={styles.section}>
        <Text style={styles.sectionHeading}>People · {people.length}</Text>
        {people.map(person => <View key={person.id} style={styles.card}>
          <View style={styles.avatar}>{person.avatar_url ? <Image source={{ uri: person.avatar_url }} style={styles.avatarImage} /> : <Text style={styles.avatarText}>{person.display_name.slice(0,1).toUpperCase()}</Text>}</View>
          <View style={styles.copy}>
            <Text numberOfLines={1} style={styles.title}>{person.display_name}</Text>
            <Text numberOfLines={2} style={styles.description}>{person.headline || [...person.services, ...person.skills].slice(0,4).join(" · ") || person.bio || "Future member"}{person.location ? ` · ${person.location}` : ""}</Text>
            <Text style={styles.meta}>{person.follower_count} followers</Text>
          </View>
          <Pressable accessibilityRole="button" accessibilityLabel={person.is_following ? `Disconnect from ${person.display_name}` : `Connect with ${person.display_name}`} disabled={pendingPeople.has(person.id)} onPress={() => void togglePerson(person)}><Text style={styles.action}>{pendingPeople.has(person.id) ? "Saving…" : person.is_following ? "Following" : "Connect"}</Text></Pressable>
        </View>)}
      </View> : null}
      {!loading && !searching && agents.length > 0 ? <View style={styles.section}>
        <Text style={styles.sectionHeading}>AI agents · {agents.length}</Text>
        {agents.map(agent => <View key={agent.id} style={styles.card}>
          <View style={styles.avatar}><Text style={styles.avatarText}>AI</Text></View>
          <View style={styles.copy}>
            <Text numberOfLines={1} style={styles.title}>{agent.title}</Text>
            <Text numberOfLines={2} style={styles.description}>{agent.description}</Text>
            <Text style={styles.meta}>{agent.category} · {agent.provider}</Text>
          </View>
          <Pressable accessibilityRole="button" accessibilityLabel={agent.is_following ? `Unfollow ${agent.title}` : `Follow ${agent.title}`} disabled={pendingAgents.has(agent.id)} onPress={() => void toggleAgent(agent)}><Text style={styles.action}>{pendingAgents.has(agent.id) ? "Saving…" : agent.is_following ? "Following" : "Follow"}</Text></Pressable>
        </View>)}
      </View> : null}
      {!error && !loading && !searching && people.length === 0 && agents.length === 0 ? <View style={styles.section}>
        <Text style={styles.emptyTitle}>{hasSearched ? "No matches found" : "Nothing to discover yet"}</Text>
        <Text style={styles.state}>{hasSearched ? "Try another name, skill or topic." : "Published agents and discoverable member profiles will appear here."}</Text>
      </View> : null}
    </ScrollView>
  );
}
