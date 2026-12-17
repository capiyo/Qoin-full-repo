import { getQoinSessionTokenAsync } from "./qoinAuth";

// Expo replaces this public environment reference in React Native builds.
// The declaration keeps the shared package type-safe in Vite/web builds
// without requiring Node.js type definitions in the browser app.
declare const process: { env: { EXPO_PUBLIC_QOIN_API_URL?: string } };
declare const __QOIN_API_URL__: string | undefined;

export type QoinWalletBalance = { currency: "KES"; balance_kes: number; available_kes?: number; reserved_kes?: number; total_kes?: number };
export type QoinPaymentTransaction = {
  id: string; type: "deposit" | "withdrawal"; amount_kes: number; phone_number: string;
  status: "initiating" | "pending" | "processing" | "succeeded" | "failed" | "rejected" | string;
  receipt_number?: string | null; created_at?: string | null;
  status_query_error?: string | null; status_query_attempts?: number;
  manual_reconciliation_required?: boolean; wallet_reversed?: boolean;
};
export type QoinPaymentHistory = { items: QoinPaymentTransaction[]; currency: "KES" };
export type QoinPaymentResult = { transaction_id: string; status: string; message: string };

function apiUrl(path: string): string {
  const runtime = globalThis as typeof globalThis & { __QOIN_API_URL?: string };
  const base = runtime.__QOIN_API_URL
    || (typeof __QOIN_API_URL__ !== "undefined" ? __QOIN_API_URL__ : undefined)
    || (typeof process !== "undefined" ? process.env.EXPO_PUBLIC_QOIN_API_URL : undefined)
    || (typeof document === "undefined" ? "http://127.0.0.1:8080" : "");
  return base.replace(/\/$/, "") + "/api/v1" + path;
}
async function paymentRequest<T>(path: string, init: RequestInit = {}): Promise<T> {
  const idToken = await getQoinSessionTokenAsync();
  const response = await fetch(apiUrl(path), {
    ...init,
    headers: {
      authorization: `Bearer ${idToken}`,
      "content-type": "application/json",
      ...(init.headers as Record<string, string> | undefined),
    },
  });
  const body = await response.json().catch(() => ({}));
  if (!response.ok) {
    const message = typeof body.error === "string" ? body.error
      : response.status === 409 ? "The wallet balance is insufficient or this request was already processed."
      : response.status === 403 ? "Withdrawals are only allowed to the M-Pesa number confirmed by a successful deposit on this account."
      : response.status === 503 ? "M-Pesa payments are not configured on the Qoin server."
      : "The payment request could not be completed.";
    throw new Error(message);
  }
  return body as T;
}
export function createQoinPaymentIdempotencyKey(): string {
  return `qoin-${Date.now()}-${Math.random().toString(36).slice(2)}-${Math.random().toString(36).slice(2)}`;
}
export function getQoinWalletBalance(): Promise<QoinWalletBalance> {
  return paymentRequest<QoinWalletBalance>("/payments/balance");
}
export function getQoinPaymentHistory(): Promise<QoinPaymentHistory> {
  return paymentRequest<QoinPaymentHistory>("/payments/transactions");
}
export function depositQoinWallet(amountKes: number, phoneNumber: string, key = createQoinPaymentIdempotencyKey()): Promise<QoinPaymentResult> {
  return paymentRequest<QoinPaymentResult>("/payments/deposit", {
    method: "POST", headers: { "idempotency-key": key },
    body: JSON.stringify({ amount_kes: amountKes, phone_number: phoneNumber }),
  });
}
export function withdrawQoinWallet(amountKes: number, phoneNumber: string, key = createQoinPaymentIdempotencyKey()): Promise<QoinPaymentResult> {
  return paymentRequest<QoinPaymentResult>("/payments/withdraw", {
    method: "POST", headers: { "idempotency-key": key },
    body: JSON.stringify({ amount_kes: amountKes, phone_number: phoneNumber }),
  });
}

export type BrokerFundingIntent = {
  transfer_id: string;
  broker_id: string;
  account_id: string;
  amount_kes: number;
  status: "manual_required" | "submitted" | "confirmed" | "failed" | string;
  funding_mode: "manual_required" | "automatic" | string;
  broker_balance_verified: boolean;
  reconciled: boolean;
  created_at?: string;
};
export type BrokerFundingIntentResult = {
  transfer: BrokerFundingIntent;
  reused: boolean;
  funding_mode: "manual_required" | "automatic" | string;
  message: string;
};
export function createBrokerFundingIntent(
  brokerId: string, accountId: string, amountKes: number,
  key = createQoinPaymentIdempotencyKey(),
): Promise<BrokerFundingIntentResult> {
  return paymentRequest<BrokerFundingIntentResult>("/broker-funding/intents", {
    method: "POST", headers: { "idempotency-key": key },
    body: JSON.stringify({ broker_id: brokerId, account_id: accountId, amount_kes: amountKes }),
  });
}
export function getBrokerFundingIntents(): Promise<{ items: BrokerFundingIntent[] }> {
  return paymentRequest<{ items: BrokerFundingIntent[] }>("/broker-funding/intents");
}
