import type { ReactNode } from "react";
import { PersistQueryClientProvider } from "@tanstack/react-query-persist-client";
import type { Persister } from "@tanstack/query-persist-client-core";
import { useEffect } from "react";
import { futureQueryClient, futureDehydrateOptions, subscribeToCacheBoundary } from "./queryClient";

const DAY = 24 * 60 * 60 * 1000;

export function FutureQueryProvider({ children, persister }: { children: ReactNode; persister: Persister }) {
  useEffect(() => subscribeToCacheBoundary(futureQueryClient, persister), [persister]);
  return (
    <PersistQueryClientProvider
      client={futureQueryClient}
      persistOptions={{
        persister,
        maxAge: DAY,
        buster: "future-cache-v1",
        dehydrateOptions: futureDehydrateOptions,
      }}
      onSuccess={() => {
        // Mutations are deliberately not persisted; there is nothing to replay.
      }}
    >
      {children}
    </PersistQueryClientProvider>
  );
}
