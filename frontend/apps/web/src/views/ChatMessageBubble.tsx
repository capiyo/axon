import { useState } from "react";
import AgentAvatar from "../views/AgentAvatar";

type Message = {
  id: string;
  role: string;
  content: string;
  created_at: string;
  answered_by?: string | null;
  author?: { agent_id: string; display_name: string; role: string; avatar_url?: string | null } | null;
};

export default function ChatMessageBubble({ message }: { message: Message }) {
  const [expanded, setExpanded] = useState(false);
  const [copied, setCopied] = useState(false);
  const authorRole = message.author?.role ?? "";
  const supervisor = /supervisor|planner|orchestrator/i.test(authorRole);
  const rightAligned = message.role === "user" || supervisor;
  const label = message.role === "user" ? "You" : message.author?.display_name ?? (message.answered_by || "Future");
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(message.content);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch {
      const field = document.createElement("textarea");
      field.value = message.content;
      field.style.position = "fixed";
      field.style.opacity = "0";
      document.body.appendChild(field);
      field.select();
      const ok = document.execCommand("copy");
      field.remove();
      setCopied(ok);
      window.setTimeout(() => setCopied(false), 1400);
    }
  };
  return (
    <article className={`future-message-row ${rightAligned ? "is-right" : "is-left"} ${supervisor ? "is-supervisor" : ""}`}>
      {!rightAligned ? (message.author?.avatar_url
        ? <img className="future-message-agent-avatar" src={message.author.avatar_url} alt="" />
        : <AgentAvatar identity={message.author?.agent_id ?? label} size={32} />) : null}
      <div className={`future-message-bubble ${rightAligned ? "bubble-right" : "bubble-left"}`}>
        <header className="future-message-meta">
          <strong>{label}</strong>
          {message.author?.role ? <span>{message.author.role.replaceAll("_", " ")}</span> : null}
          <time>{new Date(message.created_at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}</time>
        </header>
        <div className={expanded ? "future-message-content expanded" : "future-message-content collapsed"}>
          {message.content}
        </div>
        <footer className="future-message-actions">
          {message.content.split("\n").length > 5 || message.content.length > 420 ? (
            <button type="button" onClick={() => setExpanded(value => !value)}>{expanded ? "Show less" : "Expand"}</button>
          ) : null}
          <button type="button" onClick={() => void copy()} aria-label="Copy message">{copied ? "Copied" : "Copy"}</button>
        </footer>
      </div>
      {rightAligned ? (message.role !== "user" ? (message.author?.avatar_url
        ? <img className="future-message-agent-avatar" src={message.author.avatar_url} alt="" />
        : <AgentAvatar identity={message.author?.agent_id ?? label} size={32} />) : <span className="future-message-spacer" aria-hidden="true" />) : null}
    </article>
  );
}
