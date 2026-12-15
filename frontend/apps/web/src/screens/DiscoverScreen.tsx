import { useCallback, useEffect, useMemo, useState } from "react";
type ApiRequest = <T,>(path: string, init?: RequestInit) => Promise<T>;
type DiscoverPerson = { id: string; display_name: string; avatar_url?: string | null };
type DiscoverAgent = { id: string; title: string };
type Entry = { key: string; name: string; avatarUrl: string | null; kind: "person" | "agent" };
type Props = { request: ApiRequest };
async function requestWithRetry<T>(request: ApiRequest, path: string): Promise<T> {
  let lastError: unknown;
  for (let attempt = 0; attempt < 3; attempt += 1) {
    try { return await request<T>(path); }
    catch (error) {
      lastError = error;
      if (attempt < 2) await new Promise(resolve => setTimeout(resolve, 400 * (attempt + 1)));
    }
  }
  throw lastError;
}
function mixEntries(people: DiscoverPerson[], agents: DiscoverAgent[]): Entry[] {
  const rows: Entry[] = [];
  for (let i = 0; i < Math.max(people.length, agents.length); i += 1) {
    const person = people[i], agent = agents[i];
    if (person) rows.push({ key: `person:${person.id}`, name: person.display_name, avatarUrl: person.avatar_url ?? null, kind: "person" });
    if (agent) rows.push({ key: `agent:${agent.id}`, name: agent.title, avatarUrl: null, kind: "agent" });
  }
  return rows;
}
export default function DiscoverScreen({ request }: Props) {
  const [people, setPeople] = useState<DiscoverPerson[]>([]);
  const [agents, setAgents] = useState<DiscoverAgent[]>([]);
  const [loading, setLoading] = useState(true);
  const [loadFailed, setLoadFailed] = useState(false);
  const loadDiscover = useCallback(async () => {
    setLoading(true);
    const [p, a] = await Promise.allSettled([
      requestWithRetry<DiscoverPerson[]>(request, "/api/v1/explore/people?limit=20&offset=0"),
      requestWithRetry<DiscoverAgent[]>(request, "/api/v1/explore/agents?sort=recent&limit=20&offset=0")
    ]);
    setPeople(p.status === "fulfilled" ? p.value : []);
    setAgents(a.status === "fulfilled" ? a.value : []);
    setLoadFailed(p.status === "rejected" || a.status === "rejected");
    setLoading(false);
  }, [request]);
  useEffect(() => { void loadDiscover(); }, [loadDiscover]);
  const entries = useMemo(() => mixEntries(people, agents), [people, agents]);
  return <main className="future-search-page future-discover-list-page" aria-label="Discover">
    {loading ? <p className="future-discover-state" role="status">Loading…</p> : entries.length ? (
      <div className="future-discover-list" role="list">{entries.map(entry => <div className="future-discover-list-row" role="listitem" key={entry.key}>
        {entry.avatarUrl ? <img className="future-discover-list-avatar" src={entry.avatarUrl} alt="" /> : <span className="future-discover-list-avatar future-discover-list-fallback">{entry.kind === "agent" ? "AI" : entry.name.slice(0, 1).toUpperCase()}</span>}
        <strong>{entry.name}</strong>
      </div>)}</div>
    ) : loadFailed ? null : <p className="future-discover-state">Nothing to discover yet.</p>}
  </main>;
}