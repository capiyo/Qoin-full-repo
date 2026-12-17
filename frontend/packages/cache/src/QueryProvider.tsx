import type { ReactNode } from "react";
import { useEffect, useState } from "react";
import {
  PersistQueryClientProvider,
  persistQueryClientSave,
  persistQueryClientSubscribe,
} from "@tanstack/react-query-persist-client";
import type { Persister } from "@tanstack/query-persist-client-core";
import { hydrate } from "@tanstack/react-query";
import {
  qoinQueryClient,
  qoinDehydrateOptions,
  subscribeToQoinCacheBoundary,
  setQoinCachePersister,
} from "./queryClient";

declare const __DEV__: boolean;

const MAX_AGE = 24 * 60 * 60 * 1000;
const BUSTER = "qoin-cache-v1";

export function QoinQueryProvider({
  children,
  persister,
  synchronousHydration = false,
}: {
  children: ReactNode;
  persister: Persister;
  synchronousHydration?: boolean;
}) {
  const [nativeReady, setNativeReady] = useState(!synchronousHydration);
  setQoinCachePersister(persister);

  useEffect(() => {
    if (!synchronousHydration) return;
    let active = true;
    let unsubscribe: (() => void) | undefined;
    let appStateSubscription: { remove: () => void } | undefined;

    void (async () => {
      try {
        const { nativeQoinCacheReady } = await import("./persistence/nativePersister");
        await nativeQoinCacheReady;
        const persisted = await persister.restoreClient();
        if (persisted
          && Number.isFinite(persisted.timestamp)
          && Date.now() - persisted.timestamp <= MAX_AGE
          && persisted.timestamp <= Date.now() + 60_000
          && persisted.buster === BUSTER) {
          hydrate(qoinQueryClient, persisted.clientState);
        }
      } catch (error) {
        if (typeof __DEV__ !== "undefined" && __DEV__) {
          console.warn("[qoin-cache] native startup hydration failed", error);
        }
      }
      if (!active) return;
      unsubscribe = persistQueryClientSubscribe({
        queryClient: qoinQueryClient,
        persister,
        maxAge: MAX_AGE,
        buster: BUSTER,
        dehydrateOptions: qoinDehydrateOptions,
      });
      setNativeReady(true);
    })();

    void import("react-native").then(({ AppState }) => {
      if (!active) return;
      appStateSubscription = AppState.addEventListener("change", state => {
        if (state === "background" || state === "inactive") {
          void persistQueryClientSave({
            queryClient: qoinQueryClient,
            persister,
            maxAge: MAX_AGE,
            buster: BUSTER,
            dehydrateOptions: qoinDehydrateOptions,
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
    return subscribeToQoinCacheBoundary();
  }, [persister, synchronousHydration]);

  if (synchronousHydration) return nativeReady ? <>{children}</> : null;

  return (
    <PersistQueryClientProvider
      client={qoinQueryClient}
      persistOptions={{
        persister,
        maxAge: MAX_AGE,
        buster: BUSTER,
        dehydrateOptions: qoinDehydrateOptions,
      }}
    >
      {children}
    </PersistQueryClientProvider>
  );
}
