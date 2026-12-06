import { getAgentAvatarDesign } from "../../../../packages/agent-avatars/src";

export default function AgentAvatar({ identity, size = 38 }: { identity: string; size?: number }) {
  const design = getAgentAvatarDesign(identity);
  return (
    <span
      className="future-agent-avatar"
      role="img"
      aria-label="Agent avatar"
      style={{ display: "inline-flex", flexShrink: 0, alignItems: "center", justifyContent: "center", width: size, height: size, borderRadius: size * 0.34, background: design.background, color: design.foreground, fontSize: size * 0.58, border: "1px solid rgba(255,255,255,.22)" }}
    >
      <span aria-hidden="true">{design.mark}</span>
    </span>
  );
}
