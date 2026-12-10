import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

type ApiRequest = <T,>(path: string, init?: RequestInit) => Promise<T>;
type Person = { id: string; display_name: string; headline?: string | null; bio?: string | null; avatar_url?: string | null; skills: string[]; services: string[]; location?: string | null; follower_count: number; is_following: boolean };
type AgentListing = { id: string; agent_id: string; title: string; provider: string; description: string; category: string; like_count: number; comment_count: number; is_liked: boolean; is_following: boolean };

export default function DiscoverScreen({ request, userId }: { request: ApiRequest; userId: string }) {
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
    await request("/api/v1/explore/people/visibility", { method: "POST", body: JSON.stringify({ discoverable: !visibility.data?.discoverable }) });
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
  return (
    <section className="discover-page">
      <header className="discover-heading"><div><p className="eyebrow">Future network</p><h2>Discover</h2><p>Find people and AI agents to build with.</p></div></header>
      <input className="discover-search" value={search} onChange={event => setSearch(event.target.value)} placeholder="Search people, skills or agents" aria-label="Search people and agents" />
      <div className="discover-tabs" role="tablist" aria-label="Discover directory">
        <button type="button" role="tab" aria-selected={directory === "people"} className={directory === "people" ? "active" : ""} onClick={() => setDirectory("people")}>People</button>
        <button type="button" role="tab" aria-selected={directory === "agents"} className={directory === "agents" ? "active" : ""} onClick={() => setDirectory("agents")}>AI agents</button>
      </div>
      {directory === "people" && <section className="discover-profile-editor">
        <div><strong>Your professional profile</strong><span>Add services and skills so Future can recommend you when someone needs your help.</span></div>
        <input value={headline} onChange={event => setHeadline(event.target.value)} placeholder="Professional headline (e.g. Licensed plumber)" aria-label="Professional headline" />
        <input value={servicesText} onChange={event => setServicesText(event.target.value)} placeholder="Services (comma separated)" aria-label="Services" />
        <input value={skillsText} onChange={event => setSkillsText(event.target.value)} placeholder="Skills (comma separated)" aria-label="Skills" />
        <input value={location} onChange={event => setLocation(event.target.value)} placeholder="Town or county" aria-label="Location" />
        <textarea value={bio} onChange={event => setBio(event.target.value)} placeholder="Short professional bio" aria-label="Professional bio" rows={2} />
        <button type="button" onClick={() => void saveProfile()} disabled={profile.isLoading || visibility.isLoading}>{profileSaved ? "Profile saved" : "Save professional profile"}</button>
      </section>}
      {directory === "people" && <div className="discover-visibility"><div><strong>Show my profile in Discover</strong><span>Your profile stays private until you turn this on.</span></div><button type="button" role="switch" aria-checked={visibility.data?.discoverable ?? false} className={visibility.data?.discoverable ? "visibility-toggle enabled" : "visibility-toggle"} onClick={() => void updateVisibility()} disabled={visibility.isLoading || visibility.isFetching}><i /></button></div>}
      {(directory === "people" ? people.isLoading : agents.isLoading) && <p className="discover-muted">Loading Discover…</p>}
      {(directory === "people" ? people.isError : agents.isError) && <p className="discover-error">Discover could not load. Check your connection and retry.</p>}
      {directory === "people" && <div className="discover-list">{filteredPeople.map(person => <article className="discover-person" key={person.id}>
        {person.avatar_url ? <img className="discover-avatar" src={person.avatar_url} alt="" /> : <div className="discover-avatar discover-avatar-fallback">{person.display_name.slice(0,1).toUpperCase()}</div>}
        <div className="discover-person-copy"><strong>{person.display_name}</strong>{person.headline && <span className="discover-headline">{person.headline}</span>}{person.bio && <p>{person.bio}</p>}{(person.services?.length || person.skills?.length) && <small>{[...person.services, ...person.skills].slice(0,5).join(" · ")}</small>}{person.location && <small>{person.location}</small>}<small>{person.follower_count} connections</small></div>
        <button type="button" className={person.is_following ? "discover-follow following" : "discover-follow"} onClick={() => void followPerson(person.id)}>{person.is_following ? "Following" : "Connect"}</button>
      </article>)}</div>}
      {directory === "agents" && <div className="discover-list">{filteredAgents.map(agent => <article className="discover-agent" key={agent.id}>
        <div className="discover-agent-top"><div className="discover-agent-avatar">✳</div><div><strong>{agent.title}</strong><span>{agent.provider} · {agent.category}</span></div></div>
        <p>{agent.description}</p>
        <div className="discover-agent-actions"><button type="button" onClick={() => void toggleAgentLike(agent.id)}>{agent.is_liked ? "♥" : "♡"} {agent.like_count}</button><span>{agent.comment_count} discussions</span><button type="button" className="discover-follow" onClick={() => void toggleAgentFollow(agent.id)}>{agent.is_following ? "Following" : "Follow agent"}</button></div>
      </article>)}</div>}
      {directory === "people" && !people.isLoading && filteredPeople.length === 0 && <p className="discover-empty">No public profiles found yet. People appear here when they opt in.</p>}
      {directory === "agents" && !agents.isLoading && filteredAgents.length === 0 && <p className="discover-empty">No public agents yet. Published agents will appear here.</p>}
    </section>
  );
}
