// Expo statically inlines EXPO_PUBLIC_* references during bundling.
declare const process: {
  readonly env: {
    readonly EXPO_PUBLIC_QOIN_API_URL?: string;
    readonly EXPO_PUBLIC_QOIN_WS_URL?: string;
  };
};
