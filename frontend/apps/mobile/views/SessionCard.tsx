import type { Chat } from "../../../packages/contracts/src";
import AgentAvatar from "./AgentAvatar";
import { Pressable, Text, View, type TextStyle, type ViewStyle } from "react-native";

interface SessionCardStyles {
  chatCardMobile: ViewStyle;
  chatCardMobileHeader: ViewStyle;
  chatCardMobileTitle: TextStyle;
  chatCardMobileTime: TextStyle;
  chatCardMobilePreview: TextStyle;
  chatUnreadCount: TextStyle;
}

interface SessionCardProps {
  session: Chat;
  styles: SessionCardStyles;
  onOpen: () => void;
}

export default function SessionCard({ session, styles, onOpen }: SessionCardProps) {
  const last = session.last_message;
  const preview = last?.content?.trim() || "No messages yet";
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`Open conversation: ${session.title}`}
      onPress={onOpen}
      style={styles.chatCardMobile}
    >
      <View style={styles.chatCardMobileHeader}>
        <View style={{ flexDirection: "row", alignItems: "center", gap: 9, flex: 1, minWidth: 0 }}>
          <AgentAvatar identity={last?.answered_by || session.id || session.title} size={32} />
          <Text numberOfLines={1} style={styles.chatCardMobileTitle}>{session.title}</Text>
        </View>
        <Text style={styles.chatCardMobileTime}>{new Date(session.updated_at).toLocaleDateString()}</Text>
      </View>
      <Text numberOfLines={2} style={styles.chatCardMobilePreview}>{preview}</Text>
      {session.unread_count > 0 ? (
        <View style={{ position: "absolute", right: 12, bottom: 12, minWidth: 8, height: 8, borderRadius: 4, backgroundColor: "#38A8F8" }} />
      ) : null}
    </Pressable>
  );
}
