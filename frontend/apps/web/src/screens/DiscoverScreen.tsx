export default function DiscoverScreen(_props: { request: <T,>(path: string, init?: RequestInit) => Promise<T>; userId: string }) {
  return (
    <main className="future-search-page" aria-label="Search">
      <p className="future-search-hint">Search Future by name, topic, or skill.</p>
    </main>
  );
}
