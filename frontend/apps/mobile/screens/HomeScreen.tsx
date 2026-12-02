import { Pressable, Text, View } from "react-native";
import { useFutureTheme } from "../theme-provider";
type HomeTab = "chats" | "explore";
interface HomeScreenProps { activeTab: HomeTab; unreadCount: number; onTabChange: (tab: HomeTab) => void; }
export default function HomeScreen({ activeTab, unreadCount, onTabChange }: HomeScreenProps) {
  const { theme } = useFutureTheme();
  return <View accessibilityLabel="Hub navigation" style={{ position: "absolute", zIndex: 25, bottom: 20, alignSelf: "center", width: 218, flexDirection: "row", gap: 5, padding: 5, borderRadius: 999, backgroundColor: theme.color.floating, elevation: 14, shadowColor: theme.effects.shadow, shadowOpacity: 0.24, shadowRadius: 12, shadowOffset: { width: 0, height: 5 } }}>
    <Pressable accessibilityRole="tab" accessibilityState={{ selected: activeTab === "chats" }} onPress={() => onTabChange("chats")} style={{ flex: 1, minHeight: 42, borderRadius: 22, backgroundColor: activeTab === "chats" ? theme.color.selected : theme.color.surface, alignItems: "center", justifyContent: "center", flexDirection: "row", gap: 7 }}>
      <Text style={{ color: activeTab === "chats" ? theme.color.text : theme.color.textMuted, fontSize: 13, fontWeight: "800" }}>Chats</Text>
      {unreadCount > 0 ? <Text style={{ color: theme.color.text, backgroundColor: theme.color.primary, overflow: "hidden", borderRadius: 10, paddingHorizontal: 6, fontSize: 10, fontWeight: "900" }}>{unreadCount > 99 ? "99+" : unreadCount}</Text> : null}
    </Pressable>
    <Pressable accessibilityRole="tab" accessibilityState={{ selected: activeTab === "explore" }} onPress={() => onTabChange("explore")} style={{ flex: 1, minHeight: 42, borderRadius: 22, backgroundColor: activeTab === "explore" ? theme.color.selected : theme.color.surface, alignItems: "center", justifyContent: "center" }}>
      <Text style={{ color: activeTab === "explore" ? theme.color.text : theme.color.textMuted, fontSize: 13, fontWeight: "800" }}>Explore</Text>
    </Pressable>
  </View>;
}
