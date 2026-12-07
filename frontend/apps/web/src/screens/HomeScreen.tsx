interface HomeScreenProps {
  activeTab: "chats" | "explore";
  unreadCount: number;
  onTabChange: (tab: "chats" | "explore") => void;
}

/** Chats is the only destination. There is no secondary home navigation. */
export default function HomeScreen(_props: HomeScreenProps) {
  return null;
}
