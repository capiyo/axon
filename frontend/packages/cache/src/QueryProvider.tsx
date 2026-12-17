import type { ReactNode } from "react";
import { useEffect, useState } from "react";
import { PersistQueryClientProvider, persistQueryClientSave, persistQueryClientSubscribe } from "@tanstack/react-query-persist-client";
import type { Persister } from "@tanstack/query-persist-client-core";
import { hydrate } from "@tanstack/react-query";
import { futureQueryClient, futureDehydrateOptions, subscribeToCacheBoundary } from "./queryClient";

declare const __DEV__: boolean;

const DAY = 24 * 60 * 60 * 1000;
const BUSTER = "future-cache-v1";

/**
 * Native mode follows Funspot futa's startup contract: wait for encrypted
 * MMKV, hydrate the singleton QueryClient before mounting screens, then
 * subscribe persistence. This prevents a second asynchronous provider restore
 * from racing the first screen's requests or overwriting a valid snapshot.
 */
export function FutureQueryProvider({
  children,
  persister,
  synchronousHydration = false,
}: {
  children: ReactNode;
  persister: Persister;
  synchronousHydration?: boolean;
}) {
  const [nativeReady, setNativeReady] = useState(!synchronousHydration);

  useEffect(() => {
    if (!synchronousHydration) return;
    let active = true;
    let unsubscribe: (() => void) | undefined;
    let appStateSubscription: { remove: () => void } | undefined;

    void (async () => {
      try {
        const { nativeCacheReady } = await import("./persistence/nativePersister");
        await nativeCacheReady;
        const persisted = await persister.restoreClient();
        if (persisted
          && Number.isFinite(persisted.timestamp)
          && Date.now() - persisted.timestamp <= DAY
          && persisted.timestamp <= Date.now() + 60_000
          && persisted.buster === BUSTER) {
          hydrate(futureQueryClient, persisted.clientState);
        }
      } catch (error) {
        if (typeof __DEV__ !== "undefined" && __DEV__) {
          console.warn("[future-cache] native startup hydration failed", error);
        }
      }
      if (!active) return;
      unsubscribe = persistQueryClientSubscribe({
        queryClient: futureQueryClient,
        persister,
        maxAge: DAY,
        buster: BUSTER,
        dehydrateOptions: futureDehydrateOptions,
      });
      setNativeReady(true);
    })();

    void import("react-native").then(({ AppState }) => {
      if (!active) return;
      appStateSubscription = AppState.addEventListener("change", state => {
        if (state === "background" || state === "inactive") {
          void persistQueryClientSave({
            queryClient: futureQueryClient,
            persister,
            maxAge: DAY,
            buster: BUSTER,
            dehydrateOptions: futureDehydrateOptions,
          });
        }
      });
    }).catch(() => undefined);

    return () => {
      active = false;
      unsubscribe?.();
      appStateSubscription?.remove();
    };
  }, [persister, synchronousHydration]);

  useEffect(() => {
    if (synchronousHydration) return;
    return subscribeToCacheBoundary(futureQueryClient, persister);
  }, [persister, synchronousHydration]);

  if (synchronousHydration) return nativeReady ? <>{children}</> : null;

  return (
    <PersistQueryClientProvider
      client={futureQueryClient}
      persistOptions={{
        persister,
        maxAge: DAY,
        buster: BUSTER,
        dehydrateOptions: futureDehydrateOptions,
      }}
    >
      {children}
    </PersistQueryClientProvider>
  );
}
