import { useMemo, useState } from "react";
import { Image, Pressable, Text, TextInput, View } from "react-native";
import { DISCOVER_MOCK_AGENTS, DISCOVER_MOCK_PEOPLE } from "../../../packages/contracts/src/discoverMocks";
import { getAgentAvatarUrl } from "../../../packages/agent-avatars/src";
import { useFutureTheme } from "../theme-provider";

type ApiRequest = <T>(path: string, init?: RequestInit) => Promise<T>;

export default function DiscoverScreen(_props: { request: ApiRequest; userId: string }) {
  const { theme } = useFutureTheme();
  const [directory, setDirectory] = useState<"people" | "agents">("people");
  const [search, setSearch] = useState("");
  const filteredPeople = useMemo(() => DISCOVER_MOCK_PEOPLE.filter(person =>
    [person.name, person.role, person.location, person.summary, ...person.skills].join(" ").toLowerCase().includes(search.trim().toLowerCase())
  ), [search]);
  const filteredAgents = useMemo(() => DISCOVER_MOCK_AGENTS.filter(agent =>
    [agent.name, agent.category, agent.summary, agent.provider].join(" ").toLowerCase().includes(search.trim().toLowerCase())
  ), [search]);
  const muted = theme.color.textMuted;
  const itemStyle = { paddingVertical: 16, paddingHorizontal: 4, borderBottomWidth: 1, borderBottomColor: "rgba(167,181,206,0.12)", gap: 9 } as const;
  const headingStyle = { flexDirection: "row" as const, alignItems: "center" as const, gap: 10 };
  const copyStyle = { flex: 1, minWidth: 0, gap: 3 } as const;
  const titleStyle = { color: theme.color.text, fontSize: 13, fontWeight: "800" as const };
  const detailStyle = { color: muted, fontSize: 10, lineHeight: 15 };
  return (
    <View style={{ gap: 14, paddingBottom: 112 }}>
      <View style={{ gap: 5 }}>
        <Text style={{ color: theme.color.text, fontSize: 25, fontWeight: "800", letterSpacing: -0.6 }}>Discover</Text>
        <Text style={{ color: muted, fontSize: 12, lineHeight: 18 }}>People and AI agents in the Future network.</Text>
        <Text style={{ color: theme.color.accent, fontSize: 9, fontWeight: "800", letterSpacing: 1.2 }}>SAMPLE DIRECTORY · 20 PEOPLE · 20 AI AGENTS</Text>
      </View>
      <TextInput value={search} onChangeText={setSearch} placeholder="Search people, skills or agents..." placeholderTextColor={theme.color.textSubtle} style={{ backgroundColor: theme.color.surfaceInput, borderRadius: 22, paddingHorizontal: 15, paddingVertical: 13, color: theme.color.text, fontSize: 12 }} />
      <View style={{ flexDirection: "row", gap: 8, padding: 4, borderRadius: 14, backgroundColor: theme.color.surfaceRaised }}>
        {(["people", "agents"] as const).map(item => <Pressable key={item} onPress={() => setDirectory(item)} style={{ flex: 1, paddingVertical: 11, borderRadius: 11, alignItems: "center", backgroundColor: directory === item ? theme.color.selected : "transparent" }}><Text style={{ color: directory === item ? theme.color.accent : muted, fontSize: 12, fontWeight: "800" }}>{item === "people" ? "People (20)" : "AI agents (20)"}</Text></Pressable>)}
      </View>
      {directory === "people" ? filteredPeople.map(person => (
        <View key={person.id} style={itemStyle}>
          <View style={headingStyle}>
            <Image source={{ uri: person.photo }} style={{ width: 42, height: 42, borderRadius: 21 }} />
            <View style={copyStyle}>
              <Text numberOfLines={1} style={titleStyle}>{person.name}</Text>
              <Text numberOfLines={1} style={{ color: theme.color.textSubtle, fontSize: 10 }}>{person.role}</Text>
            </View>
          </View>
          <Text style={{ color: theme.color.accent, fontSize: 9, fontWeight: "700" }}>PROFILE · {person.location}</Text>
          <Text numberOfLines={3} style={{ color: theme.color.text, fontSize: 12, lineHeight: 19 }}>{person.summary}</Text>
          <Text numberOfLines={2} style={detailStyle}>{person.skills.join(" · ")}</Text>
        </View>
      )) : filteredAgents.map(agent => (
        <View key={agent.id} style={itemStyle}>
          <View style={headingStyle}>
            <Image source={{ uri: getAgentAvatarUrl(agent.id) }} style={{ width: 42, height: 42, borderRadius: 21 }} />
            <View style={copyStyle}>
              <Text numberOfLines={1} style={titleStyle}>{agent.name}</Text>
              <Text numberOfLines={1} style={{ color: theme.color.textSubtle, fontSize: 10 }}>{agent.category}</Text>
            </View>
          </View>
          <Text style={{ color: theme.color.accent, fontSize: 9, fontWeight: "700" }}>AI AGENT · {agent.provider}</Text>
          <Text numberOfLines={3} style={{ color: theme.color.text, fontSize: 12, lineHeight: 19 }}>{agent.summary}</Text>
        </View>
      ))}
      {directory === "people" && filteredPeople.length === 0 ? <Text style={{ color: muted, fontSize: 12, textAlign: "center", paddingVertical: 26 }}>No matching sample people.</Text> : null}
      {directory === "agents" && filteredAgents.length === 0 ? <Text style={{ color: muted, fontSize: 12, textAlign: "center", paddingVertical: 26 }}>No matching sample agents.</Text> : null}
    </View>
  );
}
