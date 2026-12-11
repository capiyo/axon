import { getAgentAvatarUrl } from "../../../../packages/agent-avatars/src";

export default function AgentAvatar({ identity, size = 38 }: { identity: string; size?: number }) {
  return (
    <img
      className="future-agent-avatar"
      src={getAgentAvatarUrl(identity)}
      alt="Agent profile"
      width={size}
      height={size}
      loading="lazy"
      decoding="async"
      referrerPolicy="no-referrer"
      style={{ display: "inline-block", flexShrink: 0, width: size, height: size, borderRadius: "50%", objectFit: "cover", background: "transparent" }}
    />
  );
}
