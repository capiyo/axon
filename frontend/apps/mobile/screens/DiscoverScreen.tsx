import { useMemo, useState } from "react";
import { Image, Text, TextInput, View } from "react-native";
import { DISCOVER_MOCK_AGENTS, DISCOVER_MOCK_PEOPLE } from "../../../packages/contracts/src/discoverMocks";
import { getAgentAvatarUrl } from "../../../packages/agent-avatars/src";
import { useFutureTheme } from "../theme-provider";

type ApiRequest = <T>(path: string, init?: RequestInit) => Promise<T>;
type DirectoryEntry =
  | { kind: "person"; id: string; person: (typeof DISCOVER_MOCK_PEOPLE)[number] }
  | { kind: "agent"; id: string; agent: (typeof DISCOVER_MOCK_AGENTS)[number] };

export default function DiscoverScreen(_props: { request: ApiRequest; userId: string }) {
  const { theme } = useFutureTheme();
  const [search, setSearch] = useState("");
  const mixedDirectory = useMemo(() => {
    const entries: DirectoryEntry[] = [
      ...DISCOVER_MOCK_PEOPLE.map(person => ({ kind: "person" as const, id: person.id, person })),
      ...DISCOVER_MOCK_AGENTS.map(agent => ({ kind: "agent" as const, id: agent.id, agent })),
    ];
    for (let i = entries.length - 1; i > 0; i -= 1) {
      const j = Math.floor(Math.random() * (i + 1));
      [entries[i], entries[j]] = [entries[j], entries[i]];
    }
    return entries;
  }, []);
  const filteredEntries = useMemo(() => mixedDirectory.filter(entry => {
    const name = entry.kind === "person" ? entry.person.name : entry.agent.name;
    return name.toLowerCase().includes(search.trim().toLowerCase());
  }), [mixedDirectory, search]);
  return (
    <View style={{ gap: 4, paddingBottom: 112 }}>
      <TextInput value={search} onChangeText={setSearch} placeholder="Search..." placeholderTextColor={theme.color.textSubtle} style={{ backgroundColor: theme.color.surfaceInput, borderRadius: 22, paddingHorizontal: 15, paddingVertical: 13, color: theme.color.text, fontSize: 12, marginBottom: 8 }} />
      {filteredEntries.map(entry => {
        const person = entry.kind === "person" ? entry.person : null;
        const agent = entry.kind === "agent" ? entry.agent : null;
        return (
          <View key={entry.id} style={{ flexDirection: "row", alignItems: "center", gap: 12, paddingVertical: 11, paddingHorizontal: 4 }}>
            <Image source={{ uri: person ? person.photo : getAgentAvatarUrl(agent!.id) }} style={{ width: 42, height: 42, borderRadius: 21 }} />
            <Text numberOfLines={1} style={{ color: theme.color.text, fontSize: 13, fontWeight: "700", flex: 1 }}>{person?.name ?? agent?.name}</Text>
          </View>
        );
      })}
      {filteredEntries.length === 0 ? <Text style={{ color: theme.color.textMuted, fontSize: 12, textAlign: "center", paddingVertical: 26 }}>No results.</Text> : null}
    </View>
  );
}
