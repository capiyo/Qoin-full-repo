import { useState, type FormEvent } from "react";
import { connectQoinBinanceSpotAccount } from "@qoin/core";

type Props = { onConnected?: () => void };

export default function BinanceSpotCredentialConnect({ onConnected }: Props) {
  const [expanded, setExpanded] = useState(false);
  const [apiKey, setApiKey] = useState("");
  const [apiSecret, setApiSecret] = useState("");
  const [accountId, setAccountId] = useState("binance-spot-main");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [success, setSuccess] = useState("");

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setBusy(true);
    setError("");
    setSuccess("");
    try {
      const result = await connectQoinBinanceSpotAccount({
        api_key: apiKey.trim(),
        api_secret: apiSecret,
        account_id: accountId.trim(),
      });
      setApiKey("");
      setApiSecret("");
      setSuccess("Binance Spot account verified. Trading remains locked until separately enabled after safety checks.");
      setExpanded(false);
      onConnected?.();
      if (result.trading_enabled) setSuccess("Binance Spot account connected.");
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Binance Spot connection could not be verified.");
    } finally {
      setBusy(false);
    }
  }

  return <section className="qoin-exness-connect qoin-binance-spot-connect" aria-label="Connect Binance Spot account">
    <div className="qoin-exness-connect-heading">
      <div><strong>Binance Spot connection</strong><small>Verify your own Binance Spot API key for this signed-in account.</small></div>
      <button type="button" className="qoin-live-review-button" onClick={() => setExpanded(value => !value)} aria-expanded={expanded}>
        {expanded ? "Close" : "Connect Binance Spot"}
      </button>
    </div>
    {success ? <p className="qoin-exness-connect-success" role="status">{success}</p> : null}
    {expanded ? <form onSubmit={(event) => void submit(event)} className="qoin-exness-connect-form">
      <p className="qoin-exness-connect-security">Credentials are encrypted in this browser before upload. Funspot stores only the encrypted envelope. Use an API key with read and Spot trading permissions; disable withdrawals and restrict the key by IP where possible. Never paste secrets into chat.</p>
      <label>Binance API key<input autoComplete="off" value={apiKey} onChange={event => setApiKey(event.target.value)} required maxLength={256} /></label>
      <label>Binance API secret<input type="password" autoComplete="new-password" value={apiSecret} onChange={event => setApiSecret(event.target.value)} required maxLength={256} /></label>
      <label>Funspot account reference<input autoComplete="off" value={accountId} onChange={event => setAccountId(event.target.value.replace(/[^A-Za-z0-9_-]/g, "").slice(0, 64))} required maxLength={64} /></label>
      <small>This reference identifies the linked account inside Funspot; it is not your Binance login or account number. Validation currently uses Binance production Spot. Trading is created disabled.</small>
      {error ? <p className="qoin-live-error" role="alert">{error}</p> : null}
      <button type="submit" disabled={busy || !apiKey.trim() || !apiSecret || !accountId.trim()}>
        {busy ? "Encrypting and verifying…" : "Encrypt & connect account"}
      </button>
    </form> : null}
  </section>;
}
