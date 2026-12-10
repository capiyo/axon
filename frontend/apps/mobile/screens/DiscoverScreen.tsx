import { useEffect, useMemo, useState } from "react";
import { ActivityIndicator, Image, Pressable, Switch, Text, TextInput, View } from "react-native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useFutureTheme } from "../theme-provider";

type ApiRequest = <T>(path: string, init?: RequestInit) => Promise<T>;
type Person = { id: string; display_name: string; headline?: string | null; bio?: string | null; avatar_url?: string | null; skills: string[]; services: string[]; location?: string | null; follower_count: number; is_following: boolean };
type AgentListing = { id: string; agent_id: string; title: string; provider: string; description: string; category: string; like_count: number; comment_count: number; is_liked: boolean; is_following: boolean };

export default function DiscoverScreen({ request, userId }: { request: ApiRequest; userId: string }) {
  const { theme } = useFutureTheme();
  const queryClient = useQueryClient();
  const [directory, setDirectory] = useState<"people" | "agents">("people");
  const [search, setSearch] = useState("");
  const people = useQuery({ queryKey: ["discover-people", userId], queryFn: () => request<Person[]>("/api/v1/explore/people?limit=50") });
  const agents = useQuery({ queryKey: ["discover-agents", userId], queryFn: () => request<AgentListing[]>("/api/v1/explore/agents?sort=recent&limit=50") });
  const visibility = useQuery({ queryKey: ["discover-visibility", userId], queryFn: () => request<{ discoverable: boolean }>("/api/v1/explore/people/visibility") });
  const profile = useQuery({ queryKey: ["discover-own-profile", userId], queryFn: () => request<Person>("/api/v1/explore/people/profile") });
  const [headline, setHeadline] = useState("");
  const [bio, setBio] = useState("");
  const [skillsText, setSkillsText] = useState("");
  const [servicesText, setServicesText] = useState("");
  const [location, setLocation] = useState("");
  const [profileSaved, setProfileSaved] = useState(false);
  useEffect(() => {
    if (!profile.data) return;
    setHeadline(profile.data.headline ?? "");
    setBio(profile.data.bio ?? "");
    setSkillsText((profile.data.skills ?? []).join(", "));
    setServicesText((profile.data.services ?? []).join(", "));
    setLocation(profile.data.location ?? "");
  }, [profile.data]);
  const filteredPeople = useMemo(() => (people.data ?? []).filter(person => [person.display_name, person.headline ?? "", person.bio ?? ""].join(" ").toLowerCase().includes(search.toLowerCase())), [people.data, search]);
  const filteredAgents = useMemo(() => (agents.data ?? []).filter(agent => [agent.title, agent.provider, agent.category, agent.description].join(" ").toLowerCase().includes(search.toLowerCase())), [agents.data, search]);
  const updateVisibility = async () => {
    const discoverable = !visibility.data?.discoverable;
    await request("/api/v1/explore/people/visibility", { method: "POST", body: JSON.stringify({ discoverable }) });
    await queryClient.invalidateQueries({ queryKey: ["discover-visibility", userId] });
    await queryClient.invalidateQueries({ queryKey: ["discover-people"] });
  };
  const saveProfile = async () => {
    await request("/api/v1/explore/people/profile", { method: "PUT", body: JSON.stringify({
      headline, bio, skills: skillsText.split(",").map(value => value.trim()).filter(Boolean),
      services: servicesText.split(",").map(value => value.trim()).filter(Boolean), location,
      discoverable: visibility.data?.discoverable ?? false
    }) });
    await queryClient.invalidateQueries({ queryKey: ["discover-own-profile", userId] });
    await queryClient.invalidateQueries({ queryKey: ["discover-people"] });
    setProfileSaved(true);
  };
  const followPerson = async (id: string) => {
    await request(`/api/v1/explore/people/${id}/follow`, { method: "POST" });
    await queryClient.invalidateQueries({ queryKey: ["discover-people", userId] });
  };
  const toggleAgentFollow = async (id: string) => {
    await request(`/api/v1/explore/agents/${id}/follow`, { method: "POST" });
    await queryClient.invalidateQueries({ queryKey: ["discover-agents", userId] });
  };
  const toggleAgentLike = async (id: string) => {
    await request(`/api/v1/explore/agents/${id}/like`, { method: "POST" });
    await queryClient.invalidateQueries({ queryKey: ["discover-agents", userId] });
  };
  const muted = theme.color.textMuted;
  return (
    <View style={{ gap: 18, paddingBottom: 112 }}>
      <View style={{ gap: 5 }}>
        <Text style={{ color: theme.color.text, fontSize: 25, fontWeight: "800", letterSpacing: -0.6 }}>Discover</Text>
        <Text style={{ color: muted, fontSize: 12, lineHeight: 18 }}>Find people and AI agents to build with.</Text>
      </View>
      <TextInput value={search} onChangeText={setSearch} placeholder="Search people, skills or agents" placeholderTextColor={theme.color.textSubtle} style={{ backgroundColor: theme.color.surfaceInput, borderRadius: 14, paddingHorizontal: 15, paddingVertical: 13, color: theme.color.text, fontSize: 13 }} />
      <View style={{ flexDirection: "row", gap: 8, padding: 4, borderRadius: 14, backgroundColor: theme.color.surfaceRaised }}>
        {(["people", "agents"] as const).map(item => <Pressable key={item} onPress={() => setDirectory(item)} style={{ flex: 1, paddingVertical: 11, borderRadius: 11, alignItems: "center", backgroundColor: directory === item ? theme.color.selected : "transparent" }}><Text style={{ color: directory === item ? theme.color.accent : muted, fontSize: 12, fontWeight: "800" }}>{item === "people" ? "People" : "AI agents"}</Text></Pressable>)}
      </View>
      {directory === "people" ? <View style={{ gap: 9, padding: 14, borderRadius: 14, backgroundColor: theme.color.surfaceRaised }}>
        <Text style={{ color: theme.color.text, fontSize: 12, fontWeight: "800" }}>Your professional profile</Text>
        <Text style={{ color: muted, fontSize: 10 }}>Add services and skills so Future can recommend you when someone needs your help.</Text>
        {[
          [headline, setHeadline, "Professional headline (e.g. Licensed plumber)"],
          [servicesText, setServicesText, "Services (comma separated)"],
          [skillsText, setSkillsText, "Skills (comma separated)"],
          [location, setLocation, "Town or county"],
          [bio, setBio, "Short professional bio"],
        ].map(([value, setter, placeholder]) => <TextInput key={String(placeholder)} value={String(value)} onChangeText={setter as (value: string) => void} placeholder={String(placeholder)} placeholderTextColor={theme.color.textSubtle} multiline={String(placeholder).includes("bio")} style={{ color: theme.color.text, backgroundColor: theme.color.surfaceInput, borderRadius: 10, padding: 11, fontSize: 11, minHeight: String(placeholder).includes("bio") ? 62 : 40 }} />)}
        <Pressable onPress={() => void saveProfile()} disabled={profile.isLoading || visibility.isLoading} style={{ alignSelf: "flex-start", paddingHorizontal: 15, paddingVertical: 9, borderRadius: 20, backgroundColor: theme.color.selected }}><Text style={{ color: theme.color.accent, fontSize: 10, fontWeight: "800" }}>{profileSaved ? "Profile saved" : "Save professional profile"}</Text></Pressable>
      </View> : null}
      {directory === "people" ? (
        <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", padding: 13, borderRadius: 14, backgroundColor: theme.color.surfaceRaised, gap: 12 }}>
          <View style={{ flex: 1, gap: 3 }}><Text style={{ color: theme.color.text, fontSize: 12, fontWeight: "800" }}>Show my profile in Discover</Text><Text style={{ color: muted, fontSize: 10, lineHeight: 15 }}>Your profile stays private until you turn this on.</Text></View>
          <Switch value={visibility.data?.discoverable ?? false} onValueChange={() => void updateVisibility()} disabled={visibility.isLoading} trackColor={{ false: theme.color.borderStrong, true: theme.color.accent }} />
        </View>
      ) : null}
      {(directory === "people" ? people.isLoading : agents.isLoading) ? <ActivityIndicator color={theme.color.accent} style={{ marginTop: 22 }} /> : null}
      {(directory === "people" ? people.isError : agents.isError) ? <Text style={{ color: theme.color.errorText, fontSize: 12 }}>Discover could not load. Check your connection and try again.</Text> : null}
      {directory === "people" ? filteredPeople.map(person => (
        <View key={person.id} style={{ flexDirection: "row", alignItems: "flex-start", gap: 12, paddingVertical: 14, borderBottomWidth: 1, borderBottomColor: theme.color.border }}>
          {person.avatar_url ? <Image source={{ uri: person.avatar_url }} style={{ width: 48, height: 48, borderRadius: 24 }} /> : <View style={{ width: 48, height: 48, borderRadius: 24, backgroundColor: theme.color.selected, alignItems: "center", justifyContent: "center" }}><Text style={{ color: theme.color.accent, fontSize: 17, fontWeight: "800" }}>{person.display_name.slice(0, 1).toUpperCase()}</Text></View>}
          <View style={{ flex: 1, gap: 4 }}>
            <Text style={{ color: theme.color.text, fontSize: 13, fontWeight: "800" }}>{person.display_name}</Text>
            {person.headline ? <Text style={{ color: theme.color.accent, fontSize: 11 }}>{person.headline}</Text> : null}
            {person.bio ? <Text numberOfLines={3} style={{ color: muted, fontSize: 11, lineHeight: 16 }}>{person.bio}</Text> : null}
            {(person.services?.length || person.skills?.length) ? <Text style={{ color: muted, fontSize: 10 }}>{[...person.services, ...person.skills].slice(0, 5).join(" · ")}</Text> : null}
            {person.location ? <Text style={{ color: theme.color.textSubtle, fontSize: 10 }}>{person.location}</Text> : null}
            <Text style={{ color: theme.color.textSubtle, fontSize: 10 }}>{person.follower_count} connections</Text>
            <Pressable onPress={() => void followPerson(person.id)} style={{ alignSelf: "flex-start", marginTop: 5, paddingHorizontal: 13, paddingVertical: 8, borderRadius: 20, backgroundColor: person.is_following ? theme.color.surfaceRaised : theme.color.selected }}><Text style={{ color: theme.color.accent, fontSize: 10, fontWeight: "800" }}>{person.is_following ? "Following" : "Connect"}</Text></Pressable>
          </View>
        </View>
      )) : filteredAgents.map(agent => (
        <View key={agent.id} style={{ gap: 8, paddingVertical: 14, borderBottomWidth: 1, borderBottomColor: theme.color.border }}>
          <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
            <View style={{ width: 42, height: 42, borderRadius: 14, backgroundColor: theme.color.selected, alignItems: "center", justifyContent: "center" }}><Text style={{ color: theme.color.accent, fontSize: 17, fontWeight: "800" }}>✳</Text></View>
            <View style={{ flex: 1, gap: 3 }}><Text style={{ color: theme.color.text, fontSize: 13, fontWeight: "800" }}>{agent.title}</Text><Text style={{ color: muted, fontSize: 10 }}>{agent.provider} · {agent.category}</Text></View>
          </View>
          <Text style={{ color: muted, fontSize: 11, lineHeight: 17 }}>{agent.description}</Text>
          <View style={{ flexDirection: "row", alignItems: "center", gap: 16 }}>
            <Pressable onPress={() => void toggleAgentLike(agent.id)}><Text style={{ color: theme.color.accent, fontSize: 11, fontWeight: "700" }}>{agent.is_liked ? "♥" : "♡"} {agent.like_count}</Text></Pressable>
            <Text style={{ color: muted, fontSize: 10 }}>{agent.comment_count} discussions</Text>
            <Pressable onPress={() => void toggleAgentFollow(agent.id)} style={{ marginLeft: "auto", paddingHorizontal: 13, paddingVertical: 8, borderRadius: 20, backgroundColor: theme.color.selected }}><Text style={{ color: theme.color.accent, fontSize: 10, fontWeight: "800" }}>{agent.is_following ? "Following" : "Follow agent"}</Text></Pressable>
          </View>
        </View>
      ))}
      {directory === "people" && !people.isLoading && filteredPeople.length === 0 ? <Text style={{ color: muted, fontSize: 12, textAlign: "center", paddingVertical: 26 }}>No public profiles found yet. People appear here when they opt in.</Text> : null}
      {directory === "agents" && !agents.isLoading && filteredAgents.length === 0 ? <Text style={{ color: muted, fontSize: 12, textAlign: "center", paddingVertical: 26 }}>No public agents yet. Published agents will appear here.</Text> : null}
    </View>
  );
}
