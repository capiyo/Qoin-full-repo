import type { ReactNode } from "react";
import { useEffect } from "react";
import { PersistQueryClientProvider } from "@tanstack/react-query-persist-client";
import type { Persister } from "@tanstack/query-persist-client-core";
import { qoinQueryClient, qoinDehydrateOptions, subscribeToQoinCacheBoundary, setQoinCachePersister } from "./queryClient";

const MAX_AGE = 24 * 60 * 60 * 1000;
export function QoinQueryProvider({ children, persister }: { children: ReactNode; persister: Persister }) {
  // Register synchronously so an auth-boundary clear during the first child
  // effect can remove the persisted snapshot before any private view renders.
  setQoinCachePersister(persister);
  useEffect(() => {
    const unsubscribe = subscribeToQoinCacheBoundary();
    return () => { setQoinCachePersister(undefined); unsubscribe(); };
  }, [persister]);
  return (
    <PersistQueryClientProvider client={qoinQueryClient} persistOptions={{
      persister, maxAge: MAX_AGE, buster: "qoin-cache-v1", dehydrateOptions: qoinDehydrateOptions,
    }}>
      {children}
    </PersistQueryClientProvider>
  );
}
