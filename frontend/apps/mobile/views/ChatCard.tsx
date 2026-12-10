import type { Chat } from "../../../packages/contracts/src";
import { Pressable, Text, type TextStyle, type ViewStyle } from "react-native";

interface ChatCardStyles {
  chatCardMobile: ViewStyle;
  chatCardMobileTitle: TextStyle;
  chatCardMobilePreview: TextStyle;
}

interface ChatCardProps {
  chat: Chat;
  linkedTaskCount: number;
  progress: number | null;
  styles: ChatCardStyles;
  onOpen: () => void;
  onLike: () => void;
  onArchive: () => void;
}

export default function ChatCard({ chat, styles, onOpen }: ChatCardProps) {
  return (
    <Pressable
      accessibilityRole="button"
      onPress={onOpen}
      style={[styles.chatCardMobile, { paddingHorizontal: 4, paddingVertical: 13, marginBottom: 0, borderRadius: 0, borderWidth: 0, backgroundColor: "transparent" }]}
    >
      <Text numberOfLines={2} style={styles.chatCardMobileTitle}>{chat.title}</Text>
      {chat.last_message?.content ? <Text numberOfLines={2} style={styles.chatCardMobilePreview}>{chat.last_message.content}</Text> : null}
    </Pressable>
  );
}
