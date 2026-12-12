import { useState } from "react";

export default function DiscoverScreen(_props: { request: <T,>(path: string, init?: RequestInit) => Promise<T>; userId: string }) {
  const [query, setQuery] = useState("");
  return (
    <main className="future-search-page" aria-label="Search">
      <label className="future-search-label" htmlFor="future-global-search">Search</label>
      <input
        id="future-global-search"
        className="future-search-input"
        type="search"
        value={query}
        onChange={event => setQuery(event.target.value)}
        placeholder="Search"
        autoComplete="off"
      />
    </main>
  );
}
