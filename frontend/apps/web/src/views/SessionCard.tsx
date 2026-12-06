import type { Chat } from "../../../../packages/contracts/src";
import AgentAvatar from "./AgentAvatar";

interface SessionCardProps {
  session: Chat;
  linkedTaskCount: number;
  progress: number | null;
  involvedAgents: string[];
  active: boolean;
  onOpen: () => void;
  onLike: () => void;
  onArchive: () => void;
}

function timeSince(value: string): string {
  const elapsed = Math.max(0, Date.now() - new Date(value).getTime());
  const minutes = Math.floor(elapsed / 60_000);
  if (minutes < 1) return "Just now";
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days < 7) return `${days}d ago`;
  return new Date(value).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

export default function SessionCard({
  session,
  linkedTaskCount,
  progress,
  involvedAgents,
  active,
  onOpen,
  onLike,
  onArchive
}: SessionCardProps) {
  const lastMessage = session.last_message;
  const lastActivity = lastMessage?.created_at ?? session.updated_at;
  const messageAuthor = lastMessage?.role === "assistant"
    ? (lastMessage.answered_by || "Future")
    : lastMessage?.role === "user" ? "You" : "No messages yet";
  const preview = lastMessage?.content || "This conversation is ready. Open it to send the first prompt and bring agents into the work.";

  return (
    <div
      className={active ? "chat-list-item session-card active" : "chat-list-item session-card"}
      role="button"
      tabIndex={0}
      onClick={onOpen}
      onKeyDown={event => {
        if (event.target !== event.currentTarget) return;
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          onOpen();
        }
      }}
      aria-label={`Open ${session.title} conversation`}
      aria-current={active ? "page" : undefined}
    >
      <AgentAvatar identity={lastMessage?.answered_by || session.id || session.title} size={38} />
      <span className="session-card-content">
        <span className="session-card-heading">
          <strong>{session.title}</strong>
          <small title={new Date(lastActivity).toLocaleString()}>{timeSince(lastActivity)}</small>
        </span>

        <span className="session-card-last-label">LAST MESSAGE · {messageAuthor}</span>
        <span className="session-card-preview">{preview}</span>

        <span className="session-card-agent-row">
          <span className="session-card-agent-stack" aria-label={`${involvedAgents.length} agents involved`}>
            {involvedAgents.slice(0, 4).map((agent, index) => (
              <span className="session-card-agent-avatar" key={agent} title={agent} style={{ zIndex: 5 - index }}>
                {agent.slice(0, 1).toUpperCase()}
              </span>
            ))}
            {involvedAgents.length > 4 && <span className="session-card-agent-overflow">+{involvedAgents.length - 4}</span>}
          </span>
          <span className="session-card-agent-copy">
            <strong>{involvedAgents.length ? `${involvedAgents.length} ${involvedAgents.length === 1 ? "agent" : "agents"} involved` : "No agents involved yet"}</strong>
            <small>{involvedAgents.length ? involvedAgents.slice(0, 3).join(" · ") : "Agents appear here when assigned to this conversation"}</small>
          </span>
        </span>

        {progress !== null && (
          <span className="session-card-progress-wrap">
            <span className="session-card-progress-label"><span>WORK PROGRESS</span><strong>{progress}%</strong></span>
            <span className="session-card-progress"><span style={{ width: `${progress}%` }} /></span>
          </span>
        )}

        <span className="session-card-footer">
          <span className="session-card-stats">
            <span><strong>{session.message_count}</strong> messages</span>
            <span><strong>{linkedTaskCount}</strong> {linkedTaskCount === 1 ? "task" : "tasks"}</span>
            <span title={new Date(lastActivity).toLocaleString()}>Updated {timeSince(lastActivity)}</span>
          </span>
          <span className="session-card-actions">
            {session.unread_count > 0 && <span className="chat-unread-count" aria-label={`${session.unread_count} unread messages`}>{session.unread_count > 99 ? "99+" : session.unread_count}</span>}
            <button
              type="button"
              aria-label={session.is_liked ? "Unlike conversation" : "Like conversation"}
              className="session-card-like"
              onClick={event => { event.stopPropagation(); onLike(); }}
            >{session.is_liked ? "♥" : "♡"}</button>
            <button
              type="button"
              className="session-card-archive"
              onClick={event => { event.stopPropagation(); onArchive(); }}
            >Archive</button>
          </span>
        </span>
      </span>
    </div>
  );
}
