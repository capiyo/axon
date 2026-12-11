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
      <input className="discover-search" value={search} onChange={event => setSearch(event.target.value)} placeholder="Search people, skills or agents..." aria-label="Search people and agents" />
      <div className="discover-list">{filteredEntries.map(entry => {
        const person = entry.kind === "person" ? entry.person : null;
        const agent = entry.kind === "agent" ? entry.agent : null;
        return (
          <article className="discover-chat-card" key={entry.id}>
            <img className="discover-avatar" src={person ? person.photo : getAgentAvatarUrl(agent!.id)} alt="" loading="lazy" />
            <strong>{person?.name ?? agent?.name}</strong>
          </article>
        );
      })}</div>
      {filteredEntries.length === 0 ? <p className="discover-muted">No results.</p> : null}
    </section>
  );
}
