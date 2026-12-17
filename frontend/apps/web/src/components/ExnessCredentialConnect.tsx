import { useEffect, useState, type FormEvent } from "react";
import { connectQoinExnessAccount, subscribeQoinAuth, type QoinUser } from "@qoin/core";

type Props = { onConnected?: () => void };

export default function ExnessCredentialConnect({ onConnected }: Props) {
  const [expanded, setExpanded] = useState(false);
  const [identity, setIdentity] = useState<QoinUser | null>(null);
  useEffect(() => subscribeQoinAuth(setIdentity), []);
  const [apiKey, setApiKey] = useState("");
  const [privateKey, setPrivateKey] = useState("");
  const [accountId, setAccountId] = useState("");
  const [gateway, setGateway] = useState("");
  const [paymentsHost, setPaymentsHost] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [success, setSuccess] = useState("");

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setBusy(true); setError(""); setSuccess("");
    try {
      const result = await connectQoinExnessAccount({
        api_key: apiKey.trim(),
        private_signing_key: privateKey.trim(),
        account_id: accountId.trim(),
        trader_gateway: gateway.trim(),
        payments_api_host: paymentsHost.trim(),
      });
      setApiKey(""); setPrivateKey(""); setAccountId(""); setGateway(""); setPaymentsHost("");
      setSuccess("Connected " + result.account_name + " · " + result.account_type.toUpperCase()
        + " · " + result.base_currency + ". " + result.instrument_count + " instruments verified.");
      setExpanded(false);
      onConnected?.();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Exness connection could not be verified.");
    } finally {
      setBusy(false);
    }
  }

  return <section className="qoin-exness-connect">
    <div className="qoin-exness-connect-heading">
      <div><strong>Exness account connection</strong><small>{identity?.email ? `Saved to your signed-in identity: ${identity.email}` : "Sign in to Funspot to connect a broker account."}</small></div>
      <button type="button" className="qoin-live-review-button" onClick={() => setExpanded(value => !value)} aria-expanded={expanded}>
        {expanded ? "Close" : "Connect Exness"}
      </button>
    </div>
    {success ? <p className="qoin-exness-connect-success" role="status">{success}</p> : null}
    {expanded ? <form onSubmit={(event) => void submit(event)} className="qoin-exness-connect-form">
      <p className="qoin-exness-connect-security">{identity?.email ? `This connection will belong to ${identity.email}.` : "A verified Funspot sign-in is required."} Broker credentials are encrypted in this browser before upload. Funspot stores only the encrypted envelope. Your verified Funspot account ID—not the email address—is the ownership key. After this one-time connection, the saved credentials are reused for authorized account reads; reconnect only if the broker revokes or rotates them. Never email or paste broker secrets into chat.</p>
      <label>Exness API key identifier<input autoComplete="off" value={apiKey} onChange={event => setApiKey(event.target.value)} required maxLength={4096} /></label>
      <label>Exness private signing key<input type="password" autoComplete="new-password" value={privateKey} onChange={event => setPrivateKey(event.target.value)} required maxLength={8192} /></label>
      <label>Exness platform account number<input inputMode="numeric" autoComplete="off" value={accountId} onChange={event => setAccountId(event.target.value.replace(/\\D/g, ""))} required maxLength={20} /></label>
      <label>Assigned Trader API Gateway origin<input type="url" autoComplete="url" value={gateway} onChange={event => setGateway(event.target.value)} placeholder="https://assigned-gateway-host" required /></label>
      <label>Assigned Payments API origin<input type="url" autoComplete="url" value={paymentsHost} onChange={event => setPaymentsHost(event.target.value)} placeholder="https://assigned-payments-host" required /></label>
      <small>Use the HTTPS host values supplied in your Exness API onboarding / DNS widget. Do not guess these hosts. This connector is for Exness platform accounts, not MT4/MT5.</small>
      {error ? <p className="qoin-live-error" role="alert">{error}</p> : null}
      <button type="submit" disabled={!identity || busy || !apiKey.trim() || !privateKey.trim() || !accountId.trim() || !gateway.trim() || !paymentsHost.trim()}>
        {busy ? "Encrypting and validating…" : "Encrypt & connect account"}
      </button>
    </form> : null}
  </section>;
}
