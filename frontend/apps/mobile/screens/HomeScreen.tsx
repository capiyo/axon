import { Pressable, Text, View } from "react-native";
import { useFutureTheme } from "../theme-provider";

type HomeTab = "chats" | "explore";
interface HomeScreenProps {
  activeTab: HomeTab;
  unreadCount: number;
  onTabChange: (tab: HomeTab) => void;
}

function ChatIcon({ color }: { color: string }) {
  return (
    <View style={{ width: 21, height: 19, justifyContent: "center" }}>
      <View style={{ width: 19, height: 14, borderWidth: 1.8, borderColor: color, borderRadius: 5 }} />
      <View style={{ position: "absolute", left: 4, bottom: 1, width: 6, height: 6, borderLeftWidth: 1.8, borderBottomWidth: 1.8, borderColor: color, backgroundColor: "transparent", transform: [{ rotate: "-35deg" }] }} />
    </View>
  );
}

function ExploreIcon({ color }: { color: string }) {
  return (
    <View style={{ width: 20, height: 20, borderWidth: 1.8, borderColor: color, borderRadius: 10, alignItems: "center", justifyContent: "center" }}>
      <View style={{ width: 8, height: 8, backgroundColor: color, transform: [{ rotate: "45deg" }], borderRadius: 1 }} />
    </View>
  );
}

export default function HomeScreen({ activeTab, unreadCount, onTabChange }: HomeScreenProps) {
  const { theme } = useFutureTheme();
  const inactive = theme.color.textMuted;
  const active = theme.color.link;

  return (
    <View
      accessibilityLabel="Hub navigation"
      accessibilityRole="tablist"
      style={{
        position: "absolute",
        zIndex: 25,
        bottom: 14,
        alignSelf: "center",
        width: 132,
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "center",
        gap: 8,
        padding: 6,
        borderRadius: 999,
        backgroundColor: theme.color.floating,
        elevation: 16,
        shadowColor: theme.effects.shadow,
        shadowOpacity: 0.28,
        shadowRadius: 14,
        shadowOffset: { width: 0, height: 6 }
      }}
    >
      <Pressable
        accessibilityRole="tab"
        accessibilityLabel="Chats"
        accessibilityState={{ selected: activeTab === "chats" }}
        onPress={() => onTabChange("chats")}
        style={{
          width: 48,
          height: 44,
          borderRadius: 24,
          backgroundColor: activeTab === "chats" ? theme.color.selected : "transparent",
          alignItems: "center",
          justifyContent: "center"
        }}
      >
        <ChatIcon color={activeTab === "chats" ? active : inactive} />
        {unreadCount > 0 ? (
          <View style={{ position: "absolute", top: 1, right: 2, minWidth: 16, height: 16, borderRadius: 9, paddingHorizontal: 4, alignItems: "center", justifyContent: "center", backgroundColor: theme.color.primary }}>
            <Text style={{ color: theme.color.primaryText, fontSize: 9, lineHeight: 12, fontWeight: "900" }}>{unreadCount > 99 ? "99+" : unreadCount}</Text>
          </View>
        ) : null}
      </Pressable>
      <Pressable
        accessibilityRole="tab"
        accessibilityLabel="Explore"
        accessibilityState={{ selected: activeTab === "explore" }}
        onPress={() => onTabChange("explore")}
        style={{
          width: 48,
          height: 44,
          borderRadius: 24,
          backgroundColor: activeTab === "explore" ? theme.color.selected : "transparent",
          alignItems: "center",
          justifyContent: "center"
        }}
      >
        <ExploreIcon color={activeTab === "explore" ? active : inactive} />
      </Pressable>
    </View>
  );
}
