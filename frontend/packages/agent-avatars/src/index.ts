/**
 * Forty original, offline-safe visual identities for real Future agents.
 * These are avatar designs only; they do not create or register agents.
 * Assignment is deterministic from the immutable agent ID.
 */
export type AgentAvatarDesign = { index: number; mark: string; background: string; foreground: string };

// Forty stable, remotely hosted mock portrait URLs for chat-card identities.
// Random User documents these direct portrait URLs for generated test profiles.
export const AGENT_AVATAR_PHOTOS: readonly string[] = [
  "https://randomuser.me/api/portraits/men/0.jpg",
  "https://randomuser.me/api/portraits/men/1.jpg",
  "https://randomuser.me/api/portraits/men/2.jpg",
  "https://randomuser.me/api/portraits/men/3.jpg",
  "https://randomuser.me/api/portraits/men/4.jpg",
  "https://randomuser.me/api/portraits/men/5.jpg",
  "https://randomuser.me/api/portraits/men/6.jpg",
  "https://randomuser.me/api/portraits/men/7.jpg",
  "https://randomuser.me/api/portraits/men/8.jpg",
  "https://randomuser.me/api/portraits/men/9.jpg",
  "https://randomuser.me/api/portraits/men/10.jpg",
  "https://randomuser.me/api/portraits/men/11.jpg",
  "https://randomuser.me/api/portraits/men/12.jpg",
  "https://randomuser.me/api/portraits/men/13.jpg",
  "https://randomuser.me/api/portraits/men/14.jpg",
  "https://randomuser.me/api/portraits/men/15.jpg",
  "https://randomuser.me/api/portraits/men/16.jpg",
  "https://randomuser.me/api/portraits/men/17.jpg",
  "https://randomuser.me/api/portraits/men/18.jpg",
  "https://randomuser.me/api/portraits/men/19.jpg",
  "https://randomuser.me/api/portraits/women/0.jpg",
  "https://randomuser.me/api/portraits/women/1.jpg",
  "https://randomuser.me/api/portraits/women/2.jpg",
  "https://randomuser.me/api/portraits/women/3.jpg",
  "https://randomuser.me/api/portraits/women/4.jpg",
  "https://randomuser.me/api/portraits/women/5.jpg",
  "https://randomuser.me/api/portraits/women/6.jpg",
  "https://randomuser.me/api/portraits/women/7.jpg",
  "https://randomuser.me/api/portraits/women/8.jpg",
  "https://randomuser.me/api/portraits/women/9.jpg",
  "https://randomuser.me/api/portraits/women/10.jpg",
  "https://randomuser.me/api/portraits/women/11.jpg",
  "https://randomuser.me/api/portraits/women/12.jpg",
  "https://randomuser.me/api/portraits/women/13.jpg",
  "https://randomuser.me/api/portraits/women/14.jpg",
  "https://randomuser.me/api/portraits/women/15.jpg",
  "https://randomuser.me/api/portraits/women/16.jpg",
  "https://randomuser.me/api/portraits/women/17.jpg",
  "https://randomuser.me/api/portraits/women/18.jpg",
  "https://randomuser.me/api/portraits/women/19.jpg",
] as const;

export const AGENT_AVATAR_DESIGNS: readonly AgentAvatarDesign[] = [
  { index: 0, mark: "✦", background: "#22D3EE", foreground: "#155E75" },
  { index: 1, mark: "◈", background: "#38A8F8", foreground: "#1E40AF" },
  { index: 2, mark: "⬡", background: "#4338CA", foreground: "#312E81" },
  { index: 3, mark: "✧", background: "#8B5CF6", foreground: "#581C87" },
  { index: 4, mark: "✺", background: "#A855F7", foreground: "#6B21A8" },
  { index: 5, mark: "❖", background: "#06B6D4", foreground: "#164E63" },
  { index: 6, mark: "◉", background: "#0EA5E9", foreground: "#1E3A8A" },
  { index: 7, mark: "✹", background: "#6366F1", foreground: "#3730A3" },
  { index: 8, mark: "✷", background: "#7C3AED", foreground: "#4C1D95" },
  { index: 9, mark: "✵", background: "#C084FC", foreground: "#7E22CE" },
  { index: 10, mark: "⬢", background: "#14B8A6", foreground: "#134E4A" },
  { index: 11, mark: "✥", background: "#2DD4BF", foreground: "#115E59" },
  { index: 12, mark: "✣", background: "#67E8F9", foreground: "#155E75" },
  { index: 13, mark: "✤", background: "#60A5FA", foreground: "#1E40AF" },
  { index: 14, mark: "✱", background: "#818CF8", foreground: "#3730A3" },
  { index: 15, mark: "❂", background: "#A78BFA", foreground: "#5B21B6" },
  { index: 16, mark: "✶", background: "#D946EF", foreground: "#701A75" },
  { index: 17, mark: "✸", background: "#F0ABFC", foreground: "#86198F" },
  { index: 18, mark: "✳", background: "#0891B2", foreground: "#164E63" },
  { index: 19, mark: "✴", background: "#0284C7", foreground: "#1E3A8A" },
  { index: 20, mark: "◌", background: "#4F46E5", foreground: "#312E81" },
  { index: 21, mark: "◍", background: "#7C3AED", foreground: "#3B0764" },
  { index: 22, mark: "◎", background: "#9333EA", foreground: "#581C87" },
  { index: 23, mark: "◐", background: "#0D9488", foreground: "#134E4A" },
  { index: 24, mark: "◑", background: "#0F766E", foreground: "#042F2E" },
  { index: 25, mark: "⬟", background: "#2563EB", foreground: "#172554" },
  { index: 26, mark: "⬣", background: "#4F46E5", foreground: "#1E1B4B" },
  { index: 27, mark: "⬧", background: "#7E22CE", foreground: "#3B0764" },
  { index: 28, mark: "⬨", background: "#A21CAF", foreground: "#500724" },
  { index: 29, mark: "⬩", background: "#0E7490", foreground: "#083344" },
  { index: 30, mark: "✪", background: "#1D4ED8", foreground: "#172554" },
  { index: 31, mark: "✫", background: "#6D28D9", foreground: "#2E1065" },
  { index: 32, mark: "✬", background: "#9333EA", foreground: "#3B0764" },
  { index: 33, mark: "✭", background: "#C026D3", foreground: "#701A75" },
  { index: 34, mark: "✮", background: "#0891B2", foreground: "#164E63" },
  { index: 35, mark: "❈", background: "#2563EB", foreground: "#1E3A8A" },
  { index: 36, mark: "❉", background: "#4F46E5", foreground: "#312E81" },
  { index: 37, mark: "❊", background: "#7C3AED", foreground: "#4C1D95" },
  { index: 38, mark: "❋", background: "#A855F7", foreground: "#581C87" },
  { index: 39, mark: "❃", background: "#0D9488", foreground: "#134E4A" },
] as const;

export function agentAvatarIndex(identity: string): number {
  const value = identity.trim();
  if (!value) return 0;
  let hash = 2166136261;
  for (let index = 0; index < value.length; index += 1) {
    hash ^= value.charCodeAt(index);
    hash = Math.imul(hash, 16777619);
  }
  return (hash >>> 0) % AGENT_AVATAR_DESIGNS.length;
}

export function getAgentAvatarUrl(identity: string): string {
  return AGENT_AVATAR_PHOTOS[agentAvatarIndex(identity)];
}

export function getAgentAvatarDesign(identity: string): AgentAvatarDesign {
  return AGENT_AVATAR_DESIGNS[agentAvatarIndex(identity)];
}
