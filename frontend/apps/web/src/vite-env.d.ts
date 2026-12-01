/// <reference types="vite/client" />

interface ImportMetaEnv {
  readonly VITE_QOIN_API_URL?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}
