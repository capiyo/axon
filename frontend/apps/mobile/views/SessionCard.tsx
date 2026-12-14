import { useState } from "react";
import type { Agent, Chat } from "../../../packages/contracts/src";
import AgentAvatar from "./AgentAvatar";
import { useFutureTheme } from "../theme-provider";
import { Pressable, StyleSheet, Text, View, type TextStyle, type ViewStyle } from "react-native";

interface SessionCardStyles {
  chatCardMobile: ViewStyle;
  chatCardMobileHeader: ViewStyle;
  chatCardMobileTitle: TextStyle;
  chatCardMobileTime: TextStyle;
  chatCardMobilePreview: TextStyle;
  chatCardMobileFooter: ViewStyle;
  chatCardMobileMeta: TextStyle;
  chatCardMobileActions: ViewStyle;
  chatUnreadCount: TextStyle;
  chatCardMobileLike: TextStyle;
  chatCardMobileArchive: TextStyle;
}
interface SessionCardProps {
  session: Chat;
  styles: SessionCardStyles;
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
  const minutes = Math.floor(Math.max(0, Date.now() - timestamp) / 60_000);
  if (minutes < 1) return "Just now";
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  return days < 7 ? `${days}d ago` : new Date(value).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}
const palette = {
  background: "#0B0E11",
  primary: "#EAECEF",
  secondary: "#B7BDC6",
  muted: "#848E9C",
  accent: "#F0B90B",
  outline: "#2B3139"
};
export default function SessionCard({ session, styles, involvedAgents, workspaceName, active, onOpen, onLike, onArchive }: SessionCardProps) {
  const [expanded, setExpanded] = useState(false);
  const { theme } = useFutureTheme();
  const last = session.last_message;
  const preview = last?.content?.trim() || "This conversation is ready. Open it to send the first prompt and bring Future into the work.";
  const author = last?.role === "assistant"
    ? (last.author?.display_name || last.answered_by || "Future")
    : last?.role === "user" ? "You" : "No messages yet";
  const agents = involvedAgents.slice(0, 4);
  return (
    <View style={[styles.chatCardMobile, nativeCard.card]}>
      <Pressable accessibilityRole="button" accessibilityLabel={`Open conversation: ${session.title}`} accessibilityState={{ selected: active }} onPress={onOpen} style={nativeCard.openArea}>
        <View style={nativeCard.header}>
          <View style={nativeCard.identity}>
            <AgentAvatar identity={last?.answered_by || agents[0]?.id || session.id || session.title} size={34} />
            <View style={nativeCard.titleGroup}>
              <Text numberOfLines={1} style={nativeCard.title}>{session.title}</Text>
              <Text numberOfLines={1} style={nativeCard.workspace}>{workspaceName || "Future"}</Text>
            </View>
          </View>
          <Text style={nativeCard.time}>{timeSince(last?.created_at ?? session.updated_at)}</Text>
        </View>
        <Text style={nativeCard.lastLabel}>Last message · {author}</Text>
        <Text numberOfLines={expanded ? undefined : 2} style={nativeCard.preview}>{preview}</Text>
      </Pressable>
      {preview.length > 360 ? (
        <Pressable accessibilityRole="button" accessibilityLabel={expanded ? "Show less message preview" : "Show more message preview"} onPress={() => setExpanded(value => !value)} hitSlop={8}>
          <Text style={nativeCard.expand}>{expanded ? "Show less" : "Show more"}</Text>
        </Pressable>
      ) : null}
      <View style={nativeCard.agentRow}>
        <View style={nativeCard.agentStack}>
          {agents.map((agent, index) => (
            <View key={agent.id} style={[nativeCard.agentAvatar, { marginLeft: index ? -6 : 0, zIndex: 5 - index }]}>
              <AgentAvatar identity={agent.id} size={22} />
            </View>
          ))}
        </View>
        <View style={nativeCard.agentCopy}>
          <Text numberOfLines={1} style={nativeCard.agentName}>{agents.length ? agents.map(agent => agent.display_name).join(" · ") : "Future agents"}</Text>
          <Text numberOfLines={1} style={nativeCard.agentCaption}>{agents.length ? "Working in this conversation" : "Agents join as the conversation develops"}</Text>
        </View>
      </View>
      <View style={nativeCard.footer}>
        <View style={nativeCard.stats}>
          <Text style={nativeCard.meta}><Text style={nativeCard.metaStrong}>{session.message_count}</Text> messages</Text>
          {session.unread_count > 0 ? <Text style={nativeCard.unread}>{session.unread_count > 99 ? "99+" : session.unread_count} unread</Text> : null}
        </View>
        <View style={nativeCard.actions}>
          <Pressable accessibilityRole="button" accessibilityLabel={session.is_liked ? "Unlike conversation" : "Like conversation"} accessibilityState={{ selected: session.is_liked }} onPress={onLike} hitSlop={8}>
            <Text style={nativeCard.like}>{session.is_liked ? "♥" : "♡"}</Text>
          </Pressable>
          <Pressable accessibilityRole="button" accessibilityLabel="Archive conversation" onPress={onArchive} hitSlop={8}>
            <Text style={nativeCard.archive}>Archive</Text>
          </Pressable>
        </View>
      </View>
    </View>
  );
}
const nativeCard = StyleSheet.create({
  card: { width: "100%", minWidth: 0, paddingHorizontal: 0, paddingVertical: 10, marginBottom: 4, borderWidth: 0, borderRadius: 0, backgroundColor: "transparent", shadowOpacity: 0, elevation: 0, gap: 7 },
  openArea: { gap: 7 },
  header: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 10 },
  identity: { flexDirection: "row", alignItems: "center", gap: 9, flex: 1, minWidth: 0 },
  titleGroup: { flex: 1, minWidth: 0, gap: 2 },
  title: { color: palette.primary, fontFamily: "DMSans_700Bold", fontSize: 14, fontWeight: "700", lineHeight: 17 },
  workspace: { color: palette.muted, fontFamily: "DMSans_400Regular", fontSize: 10, lineHeight: 13 },
  time: { color: palette.muted, fontFamily: "DMSans_400Regular", fontSize: 10, textAlign: "right" },
  lastLabel: { marginLeft: 43, color: palette.muted, fontFamily: "DMSans_700Bold", fontSize: 8, fontWeight: "700", lineHeight: 11 },
  preview: { marginLeft: 43, color: palette.secondary, fontFamily: "DMSans_400Regular", fontSize: 10, lineHeight: 14 },
  expand: { marginLeft: 43, paddingTop: 2, color: palette.accent, fontFamily: "DMSans_700Bold", fontSize: 9, fontWeight: "700" },
  agentRow: { flexDirection: "row", alignItems: "center", gap: 8, marginLeft: 43, minWidth: 0 },
  agentStack: { flexDirection: "row", alignItems: "center" },
  agentAvatar: { width: 22, height: 22, overflow: "hidden", borderRadius: 11, borderWidth: 1, borderColor: palette.background },
  agentCopy: { flex: 1, minWidth: 0, gap: 1 },
  agentName: { color: palette.primary, fontFamily: "DMSans_700Bold", fontSize: 9, fontWeight: "600" },
  agentCaption: { color: palette.muted, fontFamily: "DMSans_400Regular", fontSize: 8 },
  footer: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 10, marginTop: 2, marginLeft: 43 },
  stats: { flexDirection: "row", alignItems: "center", gap: 9, flex: 1, minWidth: 0 },
  meta: { color: palette.muted, fontFamily: "DMSans_400Regular", fontSize: 8 },
  metaStrong: { color: palette.primary, fontFamily: "DMSans_700Bold", fontWeight: "700" },
  unread: { color: palette.accent, fontFamily: "DMSans_700Bold", fontSize: 8, fontWeight: "700" },
  actions: { flexDirection: "row", alignItems: "center", gap: 10 },
  like: { color: palette.accent, fontFamily: "DMSans_700Bold", fontSize: 16, lineHeight: 18 },
  archive: { color: palette.muted, fontFamily: "DMSans_700Bold", fontSize: 9, fontWeight: "600" }
});
