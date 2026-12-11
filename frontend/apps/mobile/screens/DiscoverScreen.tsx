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
    const searchable = entry.kind === "person"
      ? [entry.person.name, entry.person.role, entry.person.location, entry.person.summary, ...entry.person.skills]
      : [entry.agent.name, entry.agent.category, entry.agent.summary, entry.agent.provider];
    return searchable.join(" ").toLowerCase().includes(search.trim().toLowerCase());
  }), [mixedDirectory, search]);
  const muted = theme.color.textMuted;
  return (
    <View style={{ gap: 4, paddingBottom: 112 }}>
      <TextInput value={search} onChangeText={setSearch} placeholder="Search people, skills or agents..." placeholderTextColor={theme.color.textSubtle} style={{ backgroundColor: theme.color.surfaceInput, borderRadius: 22, paddingHorizontal: 15, paddingVertical: 13, color: theme.color.text, fontSize: 12, marginBottom: 8 }} />
      {filteredEntries.map(entry => {
        const person = entry.kind === "person" ? entry.person : null;
        const agent = entry.kind === "agent" ? entry.agent : null;
        return (
          <View key={entry.id} style={{ paddingVertical: 16, paddingHorizontal: 4, gap: 9 }}>
            <View style={headingStyle}>
              <Image source={{ uri: person ? person.photo : getAgentAvatarUrl(agent!.id) }} style={{ width: 42, height: 42, borderRadius: 21 }} />
              <View style={copyStyle}>
                <Text numberOfLines={1} style={titleStyle}>{person?.name ?? agent?.name}</Text>
                <Text numberOfLines={1} style={{ color: theme.color.textSubtle, fontSize: 10 }}>{person?.role ?? agent?.category}</Text>
              </View>
            </View>
            <Text style={{ color: theme.color.accent, fontSize: 9, fontWeight: "700" }}>{person ? `PERSON · ${person.location}` : `AI AGENT · ${agent!.provider}`}</Text>
            <Text numberOfLines={3} style={{ color: theme.color.text, fontSize: 12, lineHeight: 19 }}>{person?.summary ?? agent?.summary}</Text>
            {person ? <Text numberOfLines={2} style={detailStyle}>{person.skills.join(" · ")}</Text> : null}
          </View>
        );
      })}
      {filteredEntries.length === 0 ? <Text style={{ color: muted, fontSize: 12, textAlign: "center", paddingVertical: 26 }}>No results.</Text> : null}
    </View>
  );
}          <View key={entry.id} style={{ flexDirection: "row", alignItems: "center", gap: 12, paddingVertical: 11, paddingHorizontal: 4 }}>
            <Image source={{ uri: person ? person.photo : getAgentAvatarUrl(agent!.id) }} style={{ width: 42, height: 42, borderRadius: 21 }} />
            <Text numberOfLines={1} style={{ color: theme.color.text, fontSize: 13, fontWeight: "700", flex: 1 }}>{person?.name ?? agent?.name}</Text>
          </View>
            </View>
            <Text style={{ color: theme.color.accent, fontSize: 9, fontWeight: "700" }}>{person ? `PERSON · ${person.location}` : `AI AGENT · ${agent!.provider}`}</Text>
            <Text numberOfLines={3} style={{ color: theme.color.text, fontSize: 12, lineHeight: 19 }}>{person?.summary ?? agent?.summary}</Text>
            {person ? <Text numberOfLines={2} style={detailStyle}>{person.skills.join(" · ")}</Text> : null}
          </View>
        );
      })}
      {filteredEntries.length === 0 ? <Text style={{ color: muted, fontSize: 12, textAlign: "center", paddingVertical: 26 }}>No matching people or agents.</Text> : null}
    </View>
  );
}
