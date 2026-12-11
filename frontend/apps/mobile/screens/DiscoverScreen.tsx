import { useMemo, useState } from "react";
import { Image, Pressable, Text, TextInput, View } from "react-native";
import { DISCOVER_MOCK_AGENTS, DISCOVER_MOCK_PEOPLE } from "../../../packages/contracts/src/discoverMocks";
import { getAgentAvatarUrl } from "../../../packages/agent-avatars/src";

type ApiRequest = <T>(path: string, init?: RequestInit) => Promise<T>;

export default function DiscoverScreen(_props: { request: ApiRequest; userId: string }) {
  const { theme } = require("../theme-provider") as typeof import("../theme-provider");
  const { theme: futureTheme } = useFutureTheme();
  const [directory, setDirectory] = useState<"people" | "agents">("people");
  const [search, setSearch] = useState("");
  const filteredPeople = useMemo(() => DISCOVER_MOCK_PEOPLE.filter(person =>
    [person.name, person.role, person.location, person.summary, ...person.skills].join(" ").toLowerCase().includes(search.trim().toLowerCase())
  ), [search]);
  const filteredAgents = useMemo(() => DISCOVER_MOCK_AGENTS.filter(agent =>
    [agent.name, agent.category, agent.summary, agent.provider].join(" ").toLowerCase().includes(search.trim().toLowerCase())
  ), [search]);
  const muted = futureTheme.color.textMuted;
  return (
    <View style={{ gap: 16, paddingBottom: 112 }}>
      <View style={{ gap: 5 }}>
        <Text style={{ color: futureTheme.color.text, fontSize: 25, fontWeight: "800", letterSpacing: -0.6 }}>Discover</Text>
        <Text style={{ color: muted, fontSize: 12, lineHeight: 18 }}>People and AI agents in the Future network.</Text>
        <Text style={{ color: futureTheme.color.accent, fontSize: 9, fontWeight: "800", letterSpacing: 1.2 }}>SAMPLE DIRECTORY · 20 PEOPLE · 20 AI AGENTS</Text>
      </View>
      <TextInput value={search} onChangeText={setSearch} placeholder="Search people, skills or agents..." placeholderTextColor={futureTheme.color.textSubtle} style={{ backgroundColor: futureTheme.color.surfaceInput, borderRadius: 22, paddingHorizontal: 15, paddingVertical: 13, color: futureTheme.color.text, fontSize: 12 }} />
      <View style={{ flexDirection: "row", gap: 8, padding: 4, borderRadius: 14, backgroundColor: futureTheme.color.surfaceRaised }}>
        {(["people", "agents"] as const).map(item => <Pressable key={item} onPress={() => setDirectory(item)} style={{ flex: 1, paddingVertical: 11, borderRadius: 11, alignItems: "center", backgroundColor: directory === item ? futureTheme.color.selected : "transparent" }}><Text style={{ color: directory === item ? futureTheme.color.accent : muted, fontSize: 12, fontWeight: "800" }}>{item === "people" ? "People (20)" : "AI agents (20)"}</Text></Pressable>)}
      </View>
      {directory === "people" ? filteredPeople.map(person => (
        <View key={person.id} style={{ flexDirection: "row", alignItems: "center", gap: 12, paddingVertical: 12, borderBottomWidth: 1, borderBottomColor: futureTheme.color.border }}>
          <Image source={{ uri: person.photo }} style={{ width: 54, height: 54, borderRadius: 27, backgroundColor: "transparent" }} />
          <View style={{ flex: 1, gap: 4 }}>
            <Text style={{ color: futureTheme.color.text, fontSize: 13, fontWeight: "800" }}>{person.name}</Text>
            <Text style={{ color: futureTheme.color.accent, fontSize: 11, fontWeight: "700" }}>{person.role}</Text>
            <Text numberOfLines={2} style={{ color: muted, fontSize: 10, lineHeight: 15 }}>{person.summary}</Text>
            <Text style={{ color: futureTheme.color.textSubtle, fontSize: 9 }}>{person.location} · {person.skills.join(" · ")}</Text>
          </View>
        </View>
      )) : filteredAgents.map(agent => (
        <View key={agent.id} style={{ flexDirection: "row", alignItems: "center", gap: 12, paddingVertical: 12, borderBottomWidth: 1, borderBottomColor: futureTheme.color.border }}>
          <Image source={{ uri: getAgentAvatarUrl(agent.id) }} style={{ width: 50, height: 50, borderRadius: 25, backgroundColor: "transparent" }} />
          <View style={{ flex: 1, gap: 4 }}>
            <Text style={{ color: futureTheme.color.text, fontSize: 13, fontWeight: "800" }}>{agent.name}</Text>
            <Text style={{ color: futureTheme.color.accent, fontSize: 11, fontWeight: "700" }}>{agent.category} · {agent.provider}</Text>
            <Text numberOfLines={2} style={{ color: muted, fontSize: 10, lineHeight: 15 }}>{agent.summary}</Text>
          </View>
        </View>
      ))}
      {directory === "people" && filteredPeople.length === 0 ? <Text style={{ color: muted, fontSize: 12, textAlign: "center", paddingVertical: 26 }}>No matching sample people.</Text> : null}
      {directory === "agents" && filteredAgents.length === 0 ? <Text style={{ color: muted, fontSize: 12, textAlign: "center", paddingVertical: 26 }}>No matching sample agents.</Text> : null}
    </View>
  );
}
