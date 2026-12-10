import { useState } from "react";
import type { Agent, Chat } from "../../../../packages/contracts/src";
import AgentAvatar from "./AgentAvatar";

interface SessionCardProps {
  session: Chat;
  involvedAgents: Agent[];
  workspaceName: string;
  active: boolean;
  onOpen: () => void;
  onLike: () => void;
  onArchive: () => void;
}

function timeSince(value: string): string {
  const timestamp = new Date(value).getTime();
  if (!Number.isFinite(timestamp)) return "";
  const elapsed = Math.max(0, Date.now() - timestamp);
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
  involvedAgents,
  workspaceName,
  active,
  onOpen,
  onLike,
  onArchive
}: SessionCardProps) {
  const [expanded, setExpanded] = useState(false);
  const lastMessage = session.last_message;
  const lastActivity = lastMessage?.created_at ?? session.updated_at;
  const messageAuthor = lastMessage?.role === "assistant"
    ? (lastMessage.author?.display_name || lastMessage.answered_by || "Future")
    : lastMessage?.role === "user" ? "You" : "No messages yet";
  const preview = lastMessage?.content?.trim()
    || "This conversation is ready. Open it to send the first prompt and bring Future into the work.";
  const agents = involvedAgents.slice(0, 4);

  return (
    <article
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
      <AgentAvatar identity={lastMessage?.answered_by || agents[0]?.id || session.id || session.title} size={42} />
      <span className="session-card-content">
        <span className="session-card-heading">
          <span className="session-card-title-group">
            <strong>{session.title}</strong>
            <small className="session-card-workspace">{workspaceName || "Future"}</small>
          </span>
          <time title={new Date(lastActivity).toLocaleString()}>{timeSince(lastActivity)}</time>
        </span>

        <span className="session-card-last-label">LAST MESSAGE · {messageAuthor}</span>
        <span className={expanded ? "session-card-preview is-expanded" : "session-card-preview"}>{preview}</span>
        {preview.length > 360 && (
          <button
            type="button"
            className="session-card-expand"
            aria-expanded={expanded}
            onClick={event => { event.stopPropagation(); setExpanded(value => !value); }}
          >{expanded ? "Show less" : "Show more"}</button>
        )}

        <span className="session-card-agent-row">
          <span className="session-card-agent-stack" aria-label="Agents involved">
            {agents.map(agent => (
              <span className="session-card-agent-avatar" key={agent.id} title={agent.display_name}>
                {agent.avatar_url
                  ? <img src={agent.avatar_url} alt="" />
                  : <AgentAvatar identity={agent.id} size={27} />}
              </span>
            ))}
          </span>
          <span className="session-card-agent-copy">
            <strong>{agents.length ? agents.map(agent => agent.display_name).join(" · ") : "Future agents"}</strong>
            <small>{agents.length ? "Working in this conversation" : "Agents join as the conversation develops"}</small>
          </span>
        </span>

        <span className="session-card-footer">
          <span className="session-card-stats">
            <span><strong>{session.message_count}</strong> messages</span>
            {session.unread_count > 0 && <span className="chat-unread-count">{session.unread_count > 99 ? "99+" : session.unread_count} unread</span>}
          </span>
          <span className="session-card-actions">
            <button
              type="button"
              aria-label={session.is_liked ? "Unlike conversation" : "Like conversation"}
              aria-pressed={session.is_liked}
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
    </article>
  );
}
