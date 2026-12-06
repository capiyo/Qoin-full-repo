import type { ReactNode } from "react";
import { useEffect } from "react";
import { PersistQueryClientProvider } from "@tanstack/react-query-persist-client";
import type { Persister } from "@tanstack/query-persist-client-core";
import { qoinQueryClient, qoinDehydrateOptions, subscribeToQoinCacheBoundary, registerQoinCachePersister } from "./queryClient";

const MAX_AGE = 24 * 60 * 60 * 1000;
export function QoinQueryProvider({ children, persister }: { children: ReactNode; persister: Persister }) {
  useEffect(() => {
    const unregister = registerQoinCachePersister(persister);
    const unsubscribe = subscribeToQoinCacheBoundary();
    return () => { unregister(); unsubscribe(); };
  }, [persister]);
  return (
    <PersistQueryClientProvider client={qoinQueryClient} persistOptions={{
      persister, maxAge: MAX_AGE, buster: "qoin-cache-v1", dehydrateOptions: qoinDehydrateOptions,
    }}>
      {children}
    </PersistQueryClientProvider>
  );
}
