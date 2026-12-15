import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from "react";
type ApiRequest = <T,>(path: string, init?: RequestInit) => Promise<T>;
type DiscoverPerson = { id: string; display_name: string; avatar_url?: string | null };
type DiscoverAgent = { id: string; title: string };
type Entry = { key: string; name: string; avatarUrl: string | null; kind: "person" | "agent" };
type Props = { request: ApiRequest; userId: string; initialQuery?: string };
function mixEntries(people: DiscoverPerson[], agents: DiscoverAgent[]): Entry[] {
  const rows: Entry[] = [];
  for (let i = 0; i < Math.max(people.length, agents.length); i += 1) {
    const person = people[i], agent = agents[i];
    if (person) rows.push({ key: `person:${person.id}`, name: person.display_name, avatarUrl: person.avatar_url ?? null, kind: "person" });
    if (agent) rows.push({ key: `agent:${agent.id}`, name: agent.title, avatarUrl: null, kind: "agent" });
  }
  return rows;
}
export default function DiscoverScreen({ request, initialQuery = "" }: Props) {
  const [query, setQuery] = useState(initialQuery);
  const [people, setPeople] = useState<DiscoverPerson[]>([]);
  const [agents, setAgents] = useState<DiscoverAgent[]>([]);
  const [loading, setLoading] = useState(true);
  const [searching, setSearching] = useState(false);
  const sequenceRef = useRef(0);
  const loadDiscover = useCallback(async () => {
    const sequence = ++sequenceRef.current;
    setLoading(true);
    const [p, a] = await Promise.allSettled([
      request<DiscoverPerson[]>("/api/v1/explore/people?limit=20&offset=0"),
      request<DiscoverAgent[]>("/api/v1/explore/agents?sort=recent&limit=20&offset=0")
    ]);
    if (sequence !== sequenceRef.current) return;
    setPeople(p.status === "fulfilled" ? p.value : []);
    setAgents(a.status === "fulfilled" ? a.value : []);
    setLoading(false);
  }, [request]);
  const searchFor = useCallback(async (term: string) => {
    if (!term) { setSearching(false); await loadDiscover(); return; }
    const sequence = ++sequenceRef.current;
    setLoading(false); setSearching(true);
    const encoded = encodeURIComponent(term);
    const [p, a] = await Promise.allSettled([
      request<DiscoverPerson[]>(`/api/v1/explore/people/match?q=${encoded}&limit=20`),
      request<DiscoverAgent[]>(`/api/v1/explore/agents/match?q=${encoded}&limit=20`)
    ]);
    if (sequence !== sequenceRef.current) return;
    setPeople(p.status === "fulfilled" ? p.value : []);
    setAgents(a.status === "fulfilled" ? a.value : []);
    setSearching(false);
  }, [loadDiscover, request]);
  useEffect(() => { void loadDiscover(); }, [loadDiscover]);
  useEffect(() => {
    setQuery(initialQuery);
    const timeout = setTimeout(() => { void searchFor(initialQuery.trim()); }, initialQuery.trim() ? 280 : 0);
    return () => clearTimeout(timeout);
  }, [initialQuery, searchFor]);
  const entries = useMemo(() => mixEntries(people, agents), [people, agents]);
  const runSearch = useCallback((event?: FormEvent) => { event?.preventDefault(); void searchFor(query.trim()); }, [query, searchFor]);
  return <main className="future-search-page future-discover-list-page" aria-label="Discover">
    <form className="future-discover-search" onSubmit={runSearch} role="search">
      <span aria-hidden="true">⌕</span>
      <input type="search" aria-label="Search people and agents" placeholder="Search" value={query} onChange={event => setQuery(event.target.value)} />
      <button type="submit" disabled={searching || !query.trim()}>{searching ? "Searching…" : "Search"}</button>
    </form>
    {loading || searching ? <p className="future-discover-state" role="status">{searching ? "Searching…" : "Loading…"}</p> : entries.length ? (
      <div className="future-discover-list" role="list">{entries.map(entry => <div className="future-discover-list-row" role="listitem" key={entry.key}>
        {entry.avatarUrl ? <img className="future-discover-list-avatar" src={entry.avatarUrl} alt="" /> : <span className="future-discover-list-avatar future-discover-list-fallback">{entry.kind === "agent" ? "AI" : entry.name.slice(0, 1).toUpperCase()}</span>}
        <strong>{entry.name}</strong>
      </div>)}</div>
    ) : <p className="future-discover-state">{query.trim() ? "No matches found." : "Nothing to discover yet."}</p>}
  </main>;
}