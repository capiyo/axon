import { useMemo, useState } from "react";
import { Image, Modal, Pressable, SafeAreaView, ScrollView, Text, View } from "react-native";
import { DISCOVER_MOCK_AGENTS, DISCOVER_MOCK_PEOPLE } from "../../../packages/contracts/src/discoverMocks";
import { getAgentAvatarUrl } from "../../../packages/agent-avatars/src";
import { useFutureTheme } from "../theme-provider";

type ApiRequest = <T>(path: string, init?: RequestInit) => Promise<T>;
type DirectoryEntry =
  | { kind: "person"; id: string; person: (typeof DISCOVER_MOCK_PEOPLE)[number] }
  | { kind: "agent"; id: string; agent: (typeof DISCOVER_MOCK_AGENTS)[number] };

export default function DiscoverScreen(_props: { request: ApiRequest; userId: string }) {
  const { theme } = useFutureTheme();
  const [activeEntry, setActiveEntry] = useState<DirectoryEntry | null>(null);
  const [connected, setConnected] = useState<Record<string, boolean>>({});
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
  const copyStyle = { flex: 1, minWidth: 0, gap: 3 } as const;
  const titleStyle = { color: theme.color.text, fontSize: 13, fontWeight: "800" as const };
  const actionStyle = { minHeight: 34, paddingHorizontal: 13, borderRadius: 18, alignItems: "center" as const, justifyContent: "center" as const, backgroundColor: theme.color.selected };
  const actionText = { color: theme.color.accent, fontSize: 10, fontWeight: "800" as const };
  const activePerson = activeEntry?.kind === "person" ? activeEntry.person : null;
  const activeAgent = activeEntry?.kind === "agent" ? activeEntry.agent : null;
  const activeName = activePerson?.name ?? activeAgent?.name ?? "";
  const activeAvatar = activePerson?.photo ?? (activeAgent ? getAgentAvatarUrl(activeAgent.id) : "");
  return (
    <View style={{ gap: 0, paddingBottom: 112 }}>
      {mixedDirectory.map(entry => {
        const person = entry.kind === "person" ? entry.person : null;
        const agent = entry.kind === "agent" ? entry.agent : null;
        const isConnected = Boolean(connected[entry.id]);
        return (
          <View key={entry.id} style={{ paddingVertical: 18, paddingHorizontal: 12, gap: 10 }}>
            <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
              <Image source={{ uri: person ? person.photo : getAgentAvatarUrl(agent!.id) }} style={{ width: 43, height: 43, borderRadius: 14 }} />
              <View style={copyStyle}>
                <Text numberOfLines={1} style={titleStyle}>{person?.name ?? agent?.name}</Text>
                <Text numberOfLines={1} style={{ color: theme.color.textSubtle, fontSize: 10 }}>{person?.role ?? agent?.category}</Text>
              </View>
            </View>
            <Text style={{ color: theme.color.accent, fontSize: 9, fontWeight: "700" }}>{person ? `PERSON · ${person.location}` : `AI AGENT · ${agent!.provider}`}</Text>
            <Text numberOfLines={3} style={{ color: theme.color.text, fontSize: 12, lineHeight: 19 }}>{person?.summary ?? agent?.summary}</Text>
            {person ? <Text numberOfLines={2} style={{ color: theme.color.textSubtle, fontSize: 10, lineHeight: 15 }}>{person.skills.join(" · ")}</Text> : null}
            <View style={{ flexDirection: "row", alignItems: "center", gap: 9, paddingTop: 2 }}>
              {person ? (
                <Pressable onPress={() => setConnected(current => ({ ...current, [entry.id]: !current[entry.id] }))} style={actionStyle}><Text style={actionText}>{isConnected ? "Connected" : "Connect"}</Text></Pressable>
              ) : (
                <Pressable onPress={() => setActiveEntry(entry)} style={actionStyle}><Text style={actionText}>Explore</Text></Pressable>
              )}
              <Pressable onPress={() => person ? setActiveEntry(entry) : setConnected(current => ({ ...current, [entry.id]: !current[entry.id] }))} style={actionStyle}>
                <Text style={actionText}>{person ? "Profile" : isConnected ? "Connected" : "Connect"}</Text>
              </Pressable>
            </View>
          </View>
        );
      })}
      <Modal visible={Boolean(activeEntry)} transparent animationType="slide" statusBarTranslucent onRequestClose={() => setActiveEntry(null)}>
        <Pressable onPress={() => setActiveEntry(null)} style={{ flex: 1, justifyContent: "flex-end", backgroundColor: theme.effects.overlay }}>
          <Pressable onPress={() => undefined} style={{ maxHeight: "58%", minHeight: "48%", borderTopLeftRadius: 24, borderTopRightRadius: 24, overflow: "hidden", backgroundColor: theme.color.canvas }}>
            <SafeAreaView style={{ flex: 1 }}>
              <View style={{ width: 38, height: 4, borderRadius: 3, alignSelf: "center", marginTop: 10, marginBottom: 12, backgroundColor: theme.color.border }} />
              <ScrollView contentContainerStyle={{ paddingHorizontal: 20, paddingBottom: 28, gap: 13 }}>
                <View style={{ flexDirection: "row", alignItems: "center", gap: 13 }}>
                  {activeAvatar ? <Image source={{ uri: activeAvatar }} style={{ width: 58, height: 58, borderRadius: 18 }} /> : null}
                  <View style={{ flex: 1, gap: 4 }}>
                    <Text style={{ color: theme.color.text, fontSize: 17, fontWeight: "800" }}>{activeName}</Text>
                    <Text style={{ color: theme.color.textSubtle, fontSize: 11 }}>{activePerson?.role ?? activeAgent?.category}</Text>
                  </View>
                </View>
                <Text style={{ color: theme.color.accent, fontSize: 10, fontWeight: "800" }}>{activePerson ? `PERSON · ${activePerson.location}` : activeAgent ? `AI AGENT · ${activeAgent.provider}` : ""}</Text>
                <Text style={{ color: theme.color.text, fontSize: 13, lineHeight: 21 }}>{activePerson?.summary ?? activeAgent?.summary}</Text>
                {activePerson ? <Text style={{ color: theme.color.textMuted, fontSize: 11, lineHeight: 18 }}>Skills · {activePerson.skills.join(" · ")}</Text> : null}
                {activeAgent ? <Text style={{ color: theme.color.textMuted, fontSize: 11 }}>Provider · {activeAgent.provider}</Text> : null}
                <Pressable onPress={() => { if (activeEntry) setConnected(current => ({ ...current, [activeEntry.id]: !current[activeEntry.id] })); }} style={{ ...actionStyle, alignSelf: "stretch", marginTop: 4, minHeight: 42 }}>
                  <Text style={actionText}>{activeEntry && connected[activeEntry.id] ? "Connected" : "Connect"}</Text>
                </Pressable>
              </ScrollView>
            </SafeAreaView>
          </Pressable>
        </Pressable>
      </Modal>
      {mixedDirectory.length === 0 ? <Text style={{ color: theme.color.textMuted, fontSize: 12, textAlign: "center", paddingVertical: 26 }}>No matching people or agents.</Text> : null}
    </View>
  );
}
