import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from "react";

type ApiRequest = <T,>(path: string, init?: RequestInit) => Promise<T>;
type DiscoverPerson = {
  id: string; display_name: string; headline?: string | null; bio?: string | null;
  avatar_url?: string | null; skills: string[]; services: string[];
  location?: string | null; follower_count: number; is_following: boolean;
};
type DiscoverAgent = {
  id: string; agent_id: string; title: string; provider: string;
  description: string; category: string; is_following: boolean;
};
type DiscoverProps = { request: ApiRequest; userId: string; initialQuery?: string };

export default function DiscoverScreen({ request, initialQuery = "" }: DiscoverProps) {
  const [query, setQuery] = useState(initialQuery);
  const [people, setPeople] = useState<DiscoverPerson[]>([]);
  const [agents, setAgents] = useState<DiscoverAgent[]>([]);
  const [loading, setLoading] = useState(true);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState("");
  const [hasSearched, setHasSearched] = useState(false);
  const [pendingPeople, setPendingPeople] = useState<Set<string>>(() => new Set());
  const [pendingAgents, setPendingAgents] = useState<Set<string>>(() => new Set());
  const requestSequence = useRef(0);

  const loadDiscover = useCallback(async () => {
    const sequence = ++requestSequence.current;
    setLoading(true);
    setError("");
    setPeople([]);
    setAgents([]);
    const [peopleResult, agentsResult] = await Promise.allSettled([
      request<DiscoverPerson[]>("/api/v1/explore/people?limit=20&offset=0"),
      request<DiscoverAgent[]>("/api/v1/explore/agents?sort=recent&limit=20&offset=0")
    ]);
    if (sequence !== requestSequence.current) return;
    if (peopleResult.status === "fulfilled") setPeople(peopleResult.value);
    if (agentsResult.status === "fulfilled") setAgents(agentsResult.value);
    if (peopleResult.status === "rejected" && agentsResult.status === "rejected") {
      setError("Discover could not load right now. Check your connection and try again.");
    }
    setLoading(false);
  }, [request]);

  useEffect(() => { void loadDiscover(); }, [loadDiscover]);

  const searchFor = useCallback(async (term: string) => {
    const sequence = ++requestSequence.current;
    if (!term) { setHasSearched(false); setSearching(false); await loadDiscover(); return; }
    setLoading(false);
    setPeople([]);
    setAgents([]);
    setSearching(true); setError(""); setHasSearched(true);
    const encoded = encodeURIComponent(term);
    const [peopleResult, agentsResult] = await Promise.allSettled([
      request<DiscoverPerson[]>(`/api/v1/explore/people/match?q=${encoded}&limit=20`),
      request<DiscoverAgent[]>(`/api/v1/explore/agents/match?q=${encoded}&limit=20`)
    ]);
    if (sequence !== requestSequence.current) return;
    if (peopleResult.status === "fulfilled") setPeople(peopleResult.value);
    if (agentsResult.status === "fulfilled") setAgents(agentsResult.value);
    if (peopleResult.status === "rejected" || agentsResult.status === "rejected") setError("Some search results could not load. Please retry.");
    setSearching(false);
  }, [loadDiscover, request]);
  const runSearch = useCallback((event?: FormEvent) => {
    event?.preventDefault();
    void searchFor(query.trim());
  }, [query, searchFor]);
  useEffect(() => {
    const term = initialQuery.trim();
    setQuery(initialQuery);
    const timeout = setTimeout(() => { void searchFor(term); }, term ? 280 : 0);
    return () => clearTimeout(timeout);
  }, [initialQuery, searchFor]);

  const togglePerson = useCallback(async (person: DiscoverPerson) => {
    const previous = person.is_following;
    setPendingPeople(items => new Set(items).add(person.id));
    setPeople(items => items.map(item => item.id === person.id ? { ...item, is_following: !previous, follower_count: Math.max(0, item.follower_count + (previous ? -1 : 1)) } : item));
    try {
      const result = await request<{ following: boolean }>(`/api/v1/explore/people/${person.id}/follow`, { method: "POST" });
      setPeople(items => items.map(item => item.id === person.id ? { ...item, is_following: result.following } : item));
    } catch { setPeople(items => items.map(item => item.id === person.id ? { ...item, is_following: previous, follower_count: Math.max(0, item.follower_count + (previous ? 1 : -1)) } : item)); setError("Could not update this connection. Please try again."); }
    finally { setPendingPeople(items => { const next = new Set(items); next.delete(person.id); return next; }); }
  }, [request]);

  const toggleAgent = useCallback(async (agent: DiscoverAgent) => {
    const previous = agent.is_following;
    setPendingAgents(items => new Set(items).add(agent.id));
    setAgents(items => items.map(item => item.id === agent.id ? { ...item, is_following: !previous } : item));
    try {
      const result = await request<{ following: boolean }>(`/api/v1/explore/agents/${agent.id}/follow`, { method: "POST" });
      setAgents(items => items.map(item => item.id === agent.id ? { ...item, is_following: result.following } : item));
    } catch { setAgents(items => items.map(item => item.id === agent.id ? { ...item, is_following: previous } : item)); setError("Could not update this follow. Please try again."); }
    finally { setPendingAgents(items => { const next = new Set(items); next.delete(agent.id); return next; }); }
  }, [request]);

  const empty = !error && !loading && !searching && people.length === 0 && agents.length === 0;
  const heading = useMemo(() => hasSearched ? `Results for “${query.trim()}”` : "Discover", [hasSearched, query]);

  return (
    <main className="future-search-page" aria-label="Discover">
      <header className="future-discover-heading">
        <div><p className="future-discover-eyebrow">EXPLORE FUTURE</p><h2>{heading}</h2><p>Find people, skills and published AI agents.</p></div>
      </header>
      <form className="future-discover-search" onSubmit={runSearch} role="search">
        <span aria-hidden="true">⌕</span>
        <input type="search" aria-label="Search people, skills and agents" placeholder="Search people, skills or agents" value={query} onChange={event => setQuery(event.target.value)} />
        <button type="submit" disabled={searching || !query.trim()}>{searching ? "Searching…" : "Search"}</button>
      </form>
      {error && <p className="future-discover-error" role="alert">{error}<button type="button" onClick={() => void (hasSearched ? runSearch() : loadDiscover())}>Retry</button></p>}
      {loading || searching ? <p className="future-discover-state" role="status">{searching ? "Searching Future…" : "Loading Discover…"}</p> : null}
      {!loading && !searching && people.length > 0 ? (
        <section className="future-discover-section" aria-labelledby="future-discover-people"><div className="future-discover-section-heading"><h3 id="future-discover-people">People</h3><span>{people.length}</span></div>
          {people.map(person => <article className="future-discover-card" key={person.id}>
            <div className="future-discover-card-identity">
              {person.avatar_url ? <img src={person.avatar_url} alt="" /> : <span className="future-discover-avatar">{person.display_name.slice(0,1).toUpperCase()}</span>}
              <div className="future-discover-card-copy"><strong className="future-discover-card-title">{person.display_name}</strong><span className="future-discover-card-description">{person.headline || [...person.services, ...person.skills].slice(0,4).join(" · ") || person.bio || "Future member"}{person.location ? ` · ${person.location}` : ""}</span><small className="future-discover-card-meta">{person.follower_count} followers</small></div>
            </div>
            <button type="button" className="future-discover-follow" disabled={pendingPeople.has(person.id)} onClick={() => void togglePerson(person)}>{pendingPeople.has(person.id) ? "Saving…" : person.is_following ? "Following" : "Connect"}</button>
          </article>)}
        </section>
      ) : null}
      {!loading && !searching && agents.length > 0 ? (
        <section className="future-discover-section" aria-labelledby="future-discover-agents"><div className="future-discover-section-heading"><h3 id="future-discover-agents">AI agents</h3><span>{agents.length}</span></div>
          {agents.map(agent => <article className="future-discover-card" key={agent.id}>
            <span className="future-discover-agent-icon" aria-hidden="true">AI</span>
            <div className="future-discover-card-copy"><strong className="future-discover-card-title">{agent.title}</strong><span className="future-discover-card-description">{agent.description}</span><small className="future-discover-card-meta">{agent.category} · {agent.provider}</small></div>
            <button type="button" className="future-discover-follow" disabled={pendingAgents.has(agent.id)} onClick={() => void toggleAgent(agent)}>{pendingAgents.has(agent.id) ? "Saving…" : agent.is_following ? "Following" : "Follow"}</button>
          </article>)}
        </section>
      ) : null}
      {empty ? <div className="future-discover-empty"><strong>{hasSearched ? "No matches found" : "Nothing to discover yet"}</strong><p>{hasSearched ? "Try another name, skill or topic." : "Published agents and discoverable member profiles will appear here."}</p></div> : null}
    </main>
  );
}
