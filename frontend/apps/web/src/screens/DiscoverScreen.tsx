import { useMemo, useState } from "react";
import { DISCOVER_MOCK_AGENTS, DISCOVER_MOCK_PEOPLE } from "../../../../packages/contracts/src/discoverMocks";
import { getAgentAvatarUrl } from "../../../../packages/agent-avatars/src";

type ApiRequest = <T,>(path: string, init?: RequestInit) => Promise<T>;

export default function DiscoverScreen(_props: { request: ApiRequest; userId: string }) {
  const [directory, setDirectory] = useState<"people" | "agents">("people");
  const [search, setSearch] = useState("");
  const filteredPeople = useMemo(() => DISCOVER_MOCK_PEOPLE.filter(person =>
    [person.name, person.role, person.location, person.summary, ...person.skills].join(" ").toLowerCase().includes(search.trim().toLowerCase())
  ), [search]);
  const filteredAgents = useMemo(() => DISCOVER_MOCK_AGENTS.filter(agent =>
    [agent.name, agent.category, agent.summary, agent.provider].join(" ").toLowerCase().includes(search.trim().toLowerCase())
  ), [search]);
  return (
    <section className="discover-page">
      <header className="discover-heading"><div><p className="eyebrow">Future network</p><h2>Discover</h2><p>People and AI agents in the Future network.</p><small className="discover-sample-note">SAMPLE DIRECTORY · 20 PEOPLE · 20 AI AGENTS</small></div></header>
      <input className="discover-search" value={search} onChange={event => setSearch(event.target.value)} placeholder="Search people, skills or agents..." aria-label="Search people and agents" />
      <div className="discover-tabs" role="tablist" aria-label="Discover directory">
        <button type="button" role="tab" aria-selected={directory === "people"} className={directory === "people" ? "active" : ""} onClick={() => setDirectory("people")}>People (20)</button>
        <button type="button" role="tab" aria-selected={directory === "agents"} className={directory === "agents" ? "active" : ""} onClick={() => setDirectory("agents")}>AI agents (20)</button>
      </div>
      {directory === "people" ? <div className="discover-list">{filteredPeople.map(person => (
        <article className="chat-list-item session-card discover-chat-card" key={person.id}>
          <img className="discover-avatar" src={person.photo} alt="" loading="lazy" />
          <span className="session-card-content">
            <span className="session-card-heading"><span className="session-card-title-group"><strong>{person.name}</strong><small className="session-card-workspace">{person.role}</small></span></span>
            <span className="session-card-last-label">PERSON · {person.location}</span>
            <span className="session-card-preview">{person.summary}</span>
            <span className="discover-card-skills">{person.skills.join(" · ")}</span>
          </span>
        </article>
      ))}</div> : <div className="discover-list">{filteredAgents.map(agent => (
        <article className="chat-list-item session-card discover-chat-card" key={agent.id}>
          <img className="discover-avatar" src={getAgentAvatarUrl(agent.id)} alt="" loading="lazy" />
          <span className="session-card-content">
            <span className="session-card-heading"><span className="session-card-title-group"><strong>{agent.name}</strong><small className="session-card-workspace">{agent.category}</small></span></span>
            <span className="session-card-last-label">AI AGENT · {agent.provider}</span>
            <span className="session-card-preview">{agent.summary}</span>
          </span>
        </article>
      ))}</div>}
      {directory === "people" && filteredPeople.length === 0 ? <p className="discover-muted">No matching sample people.</p> : null}
      {directory === "agents" && filteredAgents.length === 0 ? <p className="discover-muted">No matching sample agents.</p> : null}
    </section>
  );
}
