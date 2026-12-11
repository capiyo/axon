import { useState } from "react";
import type { Agent, Chat } from "../../../packages/contracts/src";
import AgentAvatar from "./AgentAvatar";
import { useFutureTheme } from "../theme-provider";
import { Image, Pressable, StyleSheet, Text, View, type TextStyle, type ViewStyle } from "react-native";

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

export default function SessionCard({
  session, styles, involvedAgents, workspaceName, onOpen, onLike, onArchive
}: SessionCardProps) {
  const [expanded, setExpanded] = useState(false);
  const { theme } = useFutureTheme();
  const last = session.last_message;
  const preview = last?.content?.trim() || "This conversation is ready. Open it to send the first prompt and bring Future into the work.";
  const author = last?.role === "assistant"
    ? (last.author?.display_name || last.answered_by || "Future")
    : last?.role === "user" ? "You" : "No messages yet";
  const agents = involvedAgents.slice(0, 4);

  return (
    <View style={styles.chatCardMobile}>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={`Open conversation: ${session.title}`}
        onPress={onOpen}
      >
        <View style={styles.chatCardMobileHeader}>
          <View style={{ flexDirection: "row", alignItems: "center", gap: 10, flex: 1, minWidth: 0 }}>
            <AgentAvatar identity={last?.answered_by || agents[0]?.id || session.id || session.title} size={40} />
            <View style={{ flex: 1, minWidth: 0, gap: 3 }}>
              <Text numberOfLines={2} style={styles.chatCardMobileTitle}>{session.title}</Text>
              <Text numberOfLines={1} style={{ color: theme.color.textSubtle, fontSize: 10 }}>{workspaceName || "Future"}</Text>
            </View>
          </View>
          <Text style={styles.chatCardMobileTime}>{timeSince(last?.created_at ?? session.updated_at)}</Text>
        </View>
        <Text style={{ color: theme.color.accent, fontSize: 9, fontWeight: "700", marginTop: 14, marginBottom: 5 }}>Last message · {author}</Text>
        <Text numberOfLines={expanded ? undefined : 5} style={styles.chatCardMobilePreview}>{preview}</Text>
      </Pressable>

      {preview.length > 360 ? (
        <Pressable accessibilityRole="button" accessibilityLabel={expanded ? "Show less message preview" : "Show more message preview"} onPress={() => setExpanded(value => !value)} hitSlop={8}>
          <Text style={{ color: theme.color.accent, fontSize: 10, fontWeight: "700", paddingTop: 5 }}>{expanded ? "Show less" : "Show more"}</Text>
        </Pressable>
      ) : null}

      <View style={{ flexDirection: "row", alignItems: "center", gap: 9, paddingTop: 8, minWidth: 0 }}>
        <View style={{ flexDirection: "row", alignItems: "center" }}>
          {agents.map((agent, index) => (
            <View key={agent.id} style={{ width: 27, height: 27, marginLeft: index ? -6 : 0, borderRadius: 9, overflow: "hidden", borderWidth: 1, borderColor: "#0A1020", zIndex: 5 - index }}>
              {agent.avatar_url
                ? <Image source={{ uri: agent.avatar_url }} style={{ width: 27, height: 27 }} />
                : <AgentAvatar identity={agent.id} size={27} />}
            </View>
          ))}
        </View>
        <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
          <Text numberOfLines={1} style={{ color: theme.color.text, fontSize: 10, fontWeight: "700" }}>
            {agents.length ? agents.map(agent => agent.display_name).join(" · ") : "Future agents"}
          </Text>
          <Text numberOfLines={1} style={{ color: theme.color.textSubtle, fontSize: 9 }}>
            {agents.length ? "Working in this conversation" : "Agents join as the conversation develops"}
          </Text>
        </View>
      </View>

      <View style={[styles.chatCardMobileFooter, { marginTop: 12, paddingTop: 10, borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: "rgba(167,181,206,0.12)" }]}>
        <View style={{ flex: 1, minWidth: 0 }}>
          <Text style={styles.chatCardMobileMeta}>{session.message_count} messages{session.unread_count > 0 ? ` · ${session.unread_count > 99 ? "99+" : session.unread_count} unread` : ""}</Text>
        </View>
        <View style={styles.chatCardMobileActions}>
          <Pressable accessibilityRole="button" accessibilityLabel={session.is_liked ? "Unlike conversation" : "Like conversation"} onPress={onLike} hitSlop={8}>
            <Text style={styles.chatCardMobileLike}>{session.is_liked ? "♥" : "♡"}</Text>
          </Pressable>
          <Pressable accessibilityRole="button" accessibilityLabel="Archive conversation" onPress={onArchive} hitSlop={8}>
            <Text style={styles.chatCardMobileArchive}>Archive</Text>
          </Pressable>
        </View>
      </View>
    </View>
  );
}
