import { useMemo, useState } from "react";
import { DISCOVER_MOCK_AGENTS, DISCOVER_MOCK_PEOPLE } from "../../../../packages/contracts/src/discoverMocks";
import { getAgentAvatarUrl } from "../../../../packages/agent-avatars/src";

type ApiRequest = <T,>(path: string, init?: RequestInit) => Promise<T>;
type DirectoryEntry =
  | { kind: "person"; id: string; person: (typeof DISCOVER_MOCK_PEOPLE)[number] }
  | { kind: "agent"; id: string; agent: (typeof DISCOVER_MOCK_AGENTS)[number] };

export default function DiscoverScreen(_props: { request: ApiRequest; userId: string }) {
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
  const activePerson = activeEntry?.kind === "person" ? activeEntry.person : null;
  const activeAgent = activeEntry?.kind === "agent" ? activeEntry.agent : null;
  const activeName = activePerson?.name ?? activeAgent?.name ?? "";
  const activeAvatar = activePerson?.photo ?? (activeAgent ? getAgentAvatarUrl(activeAgent.id) : "");
  return (
    <section className="discover-page">
      <div className="discover-list">{mixedDirectory.map(entry => {
        const person = entry.kind === "person" ? entry.person : null;
        const agent = entry.kind === "agent" ? entry.agent : null;
        const isConnected = Boolean(connected[entry.id]);
        return (
          <article className="chat-list-item session-card discover-chat-card" key={entry.id}>
            <img className="discover-avatar" src={person ? person.photo : getAgentAvatarUrl(agent!.id)} alt="" loading="lazy" />
            <span className="session-card-content">
              <span className="session-card-heading"><span className="session-card-title-group"><strong>{person?.name ?? agent?.name}</strong><small className="session-card-workspace">{person?.role ?? agent?.category}</small></span></span>
              <span className="session-card-last-label">{person ? `PERSON · ${person.location}` : `AI AGENT · ${agent!.provider}`}</span>
              <span className="session-card-preview">{person?.summary ?? agent?.summary}</span>
              {person ? <span className="discover-card-skills">{person.skills.join(" · ")}</span> : null}
              <span className="discover-actions">
                {person ? (
                  <button type="button" onClick={() => setConnected(current => ({ ...current, [entry.id]: !current[entry.id] }))}>{isConnected ? "Connected" : "Connect"}</button>
                ) : (
                  <button type="button" onClick={() => setActiveEntry(entry)}>Explore</button>
                )}
                <button type="button" onClick={() => person ? setActiveEntry(entry) : setConnected(current => ({ ...current, [entry.id]: !current[entry.id] }))}>
                  {person ? "Profile" : isConnected ? "Connected" : "Connect"}
                </button>
              </span>
            </span>
          </article>
        );
      })}</div>
      {activeEntry && (
        <div className="discover-sheet-backdrop" role="presentation" onMouseDown={event => { if (event.target === event.currentTarget) setActiveEntry(null); }}>
          <section className="discover-sheet" role="dialog" aria-modal="true" aria-label={activePerson ? "Person profile" : "Agent details"}>
            <div className="discover-sheet-handle" />
            <button type="button" className="discover-sheet-close" onClick={() => setActiveEntry(null)} aria-label="Close">×</button>
            <div className="discover-sheet-identity">
              <img src={activeAvatar} alt="" />
              <div><strong>{activeName}</strong><span>{activePerson?.role ?? activeAgent?.category}</span></div>
            </div>
            <p className="discover-sheet-label">{activePerson ? `PERSON · ${activePerson.location}` : activeAgent ? `AI AGENT · ${activeAgent.provider}` : ""}</p>
            <p className="discover-sheet-summary">{activePerson?.summary ?? activeAgent?.summary}</p>
            {activePerson && <p className="discover-sheet-detail">Skills · {activePerson.skills.join(" · ")}</p>}
            {activeAgent && <p className="discover-sheet-detail">Provider · {activeAgent.provider}</p>}
            <button type="button" className="discover-sheet-connect" onClick={() => setConnected(current => ({ ...current, [activeEntry.id]: !current[activeEntry.id] }))}>
              {connected[activeEntry.id] ? "Connected" : "Connect"}
            </button>
          </section>
        </div>
      )}
      {mixedDirectory.length === 0 && <p className="discover-muted">No matching people or agents.</p>}
    </section>
  );
}
