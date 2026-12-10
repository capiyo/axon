import type { Chat } from "../../../../packages/contracts/src";

interface ChatCardProps {
  chat: Chat;
  linkedTaskCount: number;
  progress: number | null;
  active: boolean;
  onOpen: () => void;
  onLike: () => void;
  onArchive: () => void;
}

export default function ChatCard({ chat, active, onOpen }: ChatCardProps) {
  return (
    <button type="button" className={active ? "chat-list-row active" : "chat-list-row"} onClick={onOpen}>
      <span className="chat-list-row-copy">
        <span className="chat-list-row-heading"><strong>{chat.title}</strong></span>
        {chat.last_message?.content ? <small className="chat-list-row-preview">{chat.last_message.content}</small> : null}
      </span>
    </button>
  );
}
