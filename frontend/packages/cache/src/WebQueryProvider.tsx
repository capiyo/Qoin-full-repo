import type { ReactNode } from "react";
import { PersistQueryClientProvider } from "@tanstack/react-query-persist-client";
import type { Persister } from "@tanstack/query-persist-client-core";
import {
  qoinQueryClient,
  qoinDehydrateOptions,
  setQoinCachePersister,
} from "./queryClient";

const MAX_AGE = 24 * 60 * 60 * 1000;
const BUSTER = "qoin-cache-v1";

export function WebQoinQueryProvider({
  children,
  persister,
}: {
  children: ReactNode;
  persister: Persister;
}) {
  setQoinCachePersister(persister);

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
