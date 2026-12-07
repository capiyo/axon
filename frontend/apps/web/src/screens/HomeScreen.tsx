type HomeTab = "chats" | "explore";
interface HomeScreenProps { activeTab: HomeTab; unreadCount: number; onTabChange: (tab: HomeTab) => void; }

function ChatIcon() {
  return <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
    <path d="M20 11.5a7.5 7.5 0 0 1-7.5 7.5H6l-3 2v-6.5A7.5 7.5 0 1 1 20 11.5Z" />
    <path d="M8 10h8M8 14h5" />
  </svg>;
}

function ExploreIcon() {
  return <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
    <circle cx="12" cy="12" r="9" />
    <path d="m15.8 8.2-2.3 5.3-5.3 2.3 2.3-5.3 5.3-2.3Z" />
  </svg>;
}

export default function HomeScreen({ activeTab, unreadCount, onTabChange }: HomeScreenProps) {
  return <nav className="future-floating-nav" aria-label="Main navigation">
    <button type="button" className={activeTab === "chats" ? "active" : ""} aria-label="Chats" title="Chats" aria-current={activeTab === "chats" ? "page" : undefined} onClick={() => onTabChange("chats")}>
      <ChatIcon />
      {unreadCount > 0 && <span className="future-floating-nav-badge">{unreadCount > 99 ? "99+" : unreadCount}</span>}
    </button>
    <button type="button" className={activeTab === "explore" ? "active" : ""} aria-label="Explore" title="Explore" aria-current={activeTab === "explore" ? "page" : undefined} onClick={() => onTabChange("explore")}>
      <ExploreIcon />
    </button>
  </nav>;
}
