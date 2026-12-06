// Expo statically inlines EXPO_PUBLIC_* references during bundling.
declare const process: {
  readonly env: {
    readonly EXPO_PUBLIC_QOIN_API_URL?: string;
    readonly EXPO_PUBLIC_QOIN_WS_URL?: string;
    readonly EXPO_PUBLIC_FIREBASE_API_KEY?: string;
    readonly EXPO_PUBLIC_FIREBASE_AUTH_DOMAIN?: string;
    readonly EXPO_PUBLIC_FIREBASE_PROJECT_ID?: string;
    readonly EXPO_PUBLIC_FIREBASE_STORAGE_BUCKET?: string;
    readonly EXPO_PUBLIC_FIREBASE_MESSAGING_SENDER_ID?: string;
    readonly EXPO_PUBLIC_FIREBASE_APP_ID?: string;
    readonly EXPO_PUBLIC_FIREBASE_IOS_API_KEY?: string;
    readonly EXPO_PUBLIC_FIREBASE_IOS_APP_ID?: string;
    readonly EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID?: string;
    readonly EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID?: string;
    readonly EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID?: string;
  };
};
