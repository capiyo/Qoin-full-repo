import type { ReactNode } from "react";
import { PersistQueryClientProvider } from "@tanstack/react-query-persist-client";
import type { Persister } from "@tanstack/query-persist-client-core";
import { useEffect } from "react";
import { qoinQueryClient, qoinDehydrateOptions, subscribeToQoinCacheBoundary } from "./queryClient";

const DAY = 24 * 60 * 60 * 1000;

export function QoinQueryProvider({ children, persister }: { children: ReactNode; persister: Persister }) {
  useEffect(() => subscribeToQoinCacheBoundary(qoinQueryClient, persister), [persister]);
  return (
    <PersistQueryClientProvider
      client={qoinQueryClient}
      persistOptions={{
        persister,
        maxAge: DAY,
        buster: "qoin-cache-v1",
        dehydrateOptions: qoinDehydrateOptions,
      }}
      onSuccess={() => {
        // Mutations are deliberately not persisted; there is nothing to replay.
      }}
    >
      {children}
    </PersistQueryClientProvider>
  );
}
