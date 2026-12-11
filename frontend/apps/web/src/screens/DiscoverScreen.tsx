import { useMemo, useState } from "react";
import { DISCOVER_MOCK_AGENTS, DISCOVER_MOCK_PEOPLE } from "../../../../packages/contracts/src/discoverMocks";
import { getAgentAvatarUrl } from "../../../../packages/agent-avatars/src";

type ApiRequest = <T,>(path: string, init?: RequestInit) => Promise<T>;
type DirectoryEntry =
  | { kind: "person"; id: string; person: (typeof DISCOVER_MOCK_PEOPLE)[number] }
  | { kind: "agent"; id: string; agent: (typeof DISCOVER_MOCK_AGENTS)[number] };

export default function DiscoverScreen(_props: { request: ApiRequest; userId: string }) {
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
  return (
    <section className="discover-page">
      <header className="discover-heading"><div><p className="eyebrow">Future network</p><h2>Discover</h2><p>People and AI agents in the Future network.</p><small className="discover-sample-note">20 PEOPLE · 20 AI AGENTS</small></div></header>
      <input className="discover-search" value={search} onChange={event => setSearch(event.target.value)} placeholder="Search people, skills or agents..." aria-label="Search people and agents" />
      <div className="discover-list">{filteredEntries.map(entry => {
        const person = entry.kind === "person" ? entry.person : null;
        const agent = entry.kind === "agent" ? entry.agent : null;
        return (
          <article className="chat-list-item session-card discover-chat-card" key={entry.id}>
            <img className="discover-avatar" src={person ? person.photo : getAgentAvatarUrl(agent!.id)} alt="" loading="lazy" />
            <span className="session-card-content">
              <span className="session-card-heading"><span className="session-card-title-group"><strong>{person?.name ?? agent?.name}</strong><small className="session-card-workspace">{person?.role ?? agent?.category}</small></span></span>
              <span className="session-card-last-label">{person ? `PERSON · ${person.location}` : `AI AGENT · ${agent!.provider}`}</span>
              <span className="session-card-preview">{person?.summary ?? agent?.summary}</span>
              {person ? <span className="discover-card-skills">{person.skills.join(" · ")}</span> : null}
            </span>
          </article>
        );
      })}</div>
      {filteredEntries.length === 0 ? <p className="discover-muted">No matching people or agents.</p> : null}
    </section>
  );
}
