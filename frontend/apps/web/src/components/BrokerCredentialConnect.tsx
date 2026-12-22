import { useEffect, useMemo, useState, type FormEvent } from "react";
import {
  connectQoinBrokerAccount,
  getQoinProviderCredentialCatalogue,
  getQoinBrokerCredentialConnections,
  disconnectQoinBrokerAccount,
  verifyQoinBrokerAccount,
  discoverQoinBrokerAccounts,
  getQoinBrokerFundingMethods,
  getQoinBrokerWithdrawalMethods,
  type QoinBrokerFinancialMethodsResponse,
  type QoinDiscoveredBrokerAccount,
  type QoinProviderCredentialDescriptor,
  type QoinBrokerCredentialConnection,
} from "@qoin/core";

type Props = { onConnected?: () => void };

export default function BrokerCredentialConnect({ onConnected }: Props) {
  const [providers, setProviders] = useState<QoinProviderCredentialDescriptor[]>([]);
  const [connections, setConnections] = useState<QoinBrokerCredentialConnection[]>([]);
  const [providerId, setProviderId] = useState("");
  const [values, setValues] = useState<Record<string, string>>({});
  const [expanded, setExpanded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [success, setSuccess] = useState("");
  const [discovered, setDiscovered] = useState<QoinDiscoveredBrokerAccount[]>([]);
  const [discoveryNotice, setDiscoveryNotice] = useState("");
  const [financialMethods, setFinancialMethods] = useState<Record<string, { funding?: QoinBrokerFinancialMethodsResponse; withdrawals?: QoinBrokerFinancialMethodsResponse; error?: string }>>({});

  useEffect(() => {
    let active = true;
    void getQoinBrokerCredentialConnections().then(result => {
      if (active) setConnections(result.connections.filter(item => item.status === "active"));
    }).catch(() => undefined);
    void getQoinProviderCredentialCatalogue().then(result => {
      if (!active) return;
      setProviders(result.providers);
      const first = result.providers[0];
      setProviderId(current => current || first?.provider_id || "");
      if (!providerId && first?.environments.length) setValues({ environment: first.environments[0] });
    }).catch(reason => {
      if (active) setError(reason instanceof Error ? reason.message : "Provider credential catalogue is unavailable.");
    });
    return () => { active = false; };
  }, []);

  const selected = useMemo(
    () => providers.find(provider => provider.provider_id === providerId),
    [providers, providerId],
  );

  function update(key: string, value: string) {
    setValues(current => ({ ...current, [key]: value }));
  }

  async function refreshDiscovery() {
    setBusy(true);
    setError("");
    setDiscoveryNotice("");
    try {
      const result = await discoverQoinBrokerAccounts();
      setDiscovered(result.items);
      const unsupportedCount = result.unsupported.length;
      const failedCount = result.failed.length;
      setDiscoveryNotice(
        result.items.length + " linked account(s) confirmed by provider inventory."
        + (unsupportedCount ? " " + unsupportedCount + " provider(s) do not expose discovery." : "")
        + (failedCount ? " " + failedCount + " provider check(s) failed." : "")
        + " Account verification remains a separate step."
      );
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Broker account discovery failed.");
    } finally {
      setBusy(false);
    }
  }

  async function refreshFinancialMethods(brokerId: string, accountId: string) {
    const key = brokerId + ":" + accountId;
    setBusy(true);
    setFinancialMethods(current => ({ ...current, [key]: {} }));
    try {
      const [funding, withdrawals] = await Promise.allSettled([
        getQoinBrokerFundingMethods(brokerId, accountId),
        getQoinBrokerWithdrawalMethods(brokerId, accountId),
      ]);
      setFinancialMethods(current => ({
        ...current,
        [key]: {
          ...(funding.status === "fulfilled" ? { funding: funding.value } : {}),
          ...(withdrawals.status === "fulfilled" ? { withdrawals: withdrawals.value } : {}),
          ...((funding.status === "rejected" || withdrawals.status === "rejected")
            ? { error: "One or more financial rails are unsupported or unavailable for this verified account." } : {}),
        },
      }));
    } finally {
      setBusy(false);
    }
  }

  async function verify(brokerId: string, accountId: string) {
    setBusy(true);
    setError("");
    setSuccess("");
    try {
      const result = await verifyQoinBrokerAccount(brokerId, accountId);
      setSuccess(result.trading_enabled
        ? "Provider verified " + brokerId + " · " + accountId + ". Scanner selection is available subject to funding and risk gates."
        : "Provider verified " + brokerId + " · " + accountId + ", but trading is disabled at the broker.");
      await onConnected?.();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Provider account verification failed; live trading remains locked.");
    } finally {
      setBusy(false);
    }
  }

  async function disconnect(brokerId: string, accountId: string) {
    setBusy(true);
    setError("");
    try {
      await disconnectQoinBrokerAccount(brokerId, accountId);
      try {
        const linked = await getQoinBrokerCredentialConnections();
        setConnections(linked.connections.filter(item => item.status === "active"));
      } catch { /* The successful connection remains valid if the metadata refresh is unavailable. */ }
      onConnected?.();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Broker credentials could not be revoked.");
    } finally {
      setBusy(false);
    }
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!selected) return;
    setBusy(true);
    setError("");
    setSuccess("");
    try {
      const result = await connectQoinBrokerAccount(selected.provider_id, values);
      let accountVerificationNotice = " Provider account verification is pending; live trading remains locked.";
      try {
        const verification = await verifyQoinBrokerAccount(result.broker_id, result.account_id);
        accountVerificationNotice = verification.trading_enabled
          ? " Provider account verified; scanner selection is now available subject to funding and risk gates."
          : " Provider account verified, but the broker reports trading disabled.";
      } catch (verificationError) {
        accountVerificationNotice += verificationError instanceof Error ? " " + verificationError.message : "";
      }
      setValues({});
      setSuccess("Connected " + result.account_name + " · " + result.account_type.toUpperCase()
        + (result.environment ? " · " + result.environment.toUpperCase() : "") + "." + accountVerificationNotice);
      setExpanded(false);
      const linked = await getQoinBrokerCredentialConnections();
      setConnections(linked.connections.filter(item => item.status === "active"));
      onConnected?.();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Broker credentials could not be verified.");
    } finally {
      setBusy(false);
    }
  }

  return <section className="qoin-exness-connect qoin-provider-credential-connect">
    <div className="qoin-exness-connect-heading">
      <div><strong>Connect broker account</strong><small>Choose a provider and enter credentials. Fields are supplied by the provider catalogue.</small></div>
      <button type="button" className="qoin-live-review-button" onClick={() => setExpanded(value => !value)} aria-expanded={expanded}>
        {expanded ? "Close" : "Connect broker"}
      </button>
    </div>
    {success ? <p className="qoin-exness-connect-success" role="status">{success}</p> : null}
    <div className="qoin-exness-connect-security">
      <button type="button" disabled={busy} onClick={() => void refreshDiscovery()}>
        {busy ? "Checking providers…" : "Refresh linked account inventory"}
      </button>
      {discoveryNotice ? <small role="status">{discoveryNotice}</small> : null}
      {discovered.map(account => <div key={account.broker_id + ":" + account.account_id}>
        <span>{account.broker_id} · {account.display_name || account.account_id} · {account.environment}</span>
        <small>{account.account_currency || "Currency not supplied"} · linked account; verification required</small>
        <button type="button" disabled={busy} onClick={() => void verify(account.broker_id, account.account_id)}>Verify account</button>
      </div>)}
    </div>
    {connections.length ? <div className="qoin-exness-connect-security">
      <strong>Connected accounts</strong>
      {connections.map(connection => <div key={connection.broker_id + ":" + connection.account_id}>
        <span>{connection.broker_id} · {connection.account_id}</span>
        <button type="button" disabled={busy} onClick={() => void verify(connection.broker_id, connection.account_id)}>Verify account</button>
        <button type="button" disabled={busy} onClick={() => void refreshFinancialMethods(connection.broker_id, connection.account_id)}>View funding & withdrawal methods</button>
        <button type="button" disabled={busy} onClick={() => void disconnect(connection.broker_id, connection.account_id)}>Disconnect</button>
        {financialMethods[connection.broker_id + ":" + connection.account_id] ? <div>
          {financialMethods[connection.broker_id + ":" + connection.account_id].error ? <small role="status">{financialMethods[connection.broker_id + ":" + connection.account_id].error}</small> : null}
          {(["funding", "withdrawals"] as const).map(kind => {
            const result = financialMethods[connection.broker_id + ":" + connection.account_id][kind];
            return result ? <div key={kind}>
              <strong>{kind === "funding" ? "Funding methods" : "Withdrawal methods"}</strong>
              {result.methods.length ? result.methods.map(item => <small key={item.method_id}>{item.display_name} · {item.currency}{item.requires_manual_completion ? " · manual completion" : ""}</small>) : <small>No supported methods returned by this provider.</small>}
              <small>{result.message}</small>
            </div> : null;
          })}
        </div> : null}
      </div>)}
    </div> : null}
    {expanded ? <form onSubmit={event => void submit(event)} className="qoin-exness-connect-form">
      <p className="qoin-exness-connect-security">Credentials are encrypted in this browser before upload. Qoin stores only the encrypted envelope. Never paste broker secrets into chat.</p>
      <label>Provider
        <select value={providerId} onChange={event => {
          const next = providers.find(provider => provider.provider_id === event.target.value);
          setProviderId(event.target.value);
          setValues(next?.environments.length ? { environment: next.environments[0] } : {});
          setError("");
        }}>
          {providers.map(provider => <option key={provider.provider_id} value={provider.provider_id}>{provider.display_name}</option>)}
        </select>
      </label>
      {selected?.environments.length ? <label>Trading environment
        <select value={values.environment || selected.environments[0]} onChange={event => update("environment", event.target.value)}>
          {selected.environments.map(environment => <option key={environment} value={environment}>{environment.toUpperCase()}</option>)}
        </select>
      </label> : null}
      {selected?.fields.map(field => <label key={field.key}>{field.label}
        <input
          type={field.input_type}
          autoComplete={field.secret ? "new-password" : "off"}
          value={values[field.key] || ""}
          onChange={event => update(field.key, event.target.value)}
          required={field.required}
          maxLength={field.key === "private_signing_key" ? 8192 : 4096}
        />
      </label>)}
      {error ? <p className="qoin-live-error" role="alert">{error}</p> : null}
      <button type="submit" disabled={busy || !selected || selected.fields.some(field => field.required && !values[field.key]?.trim())}>
        {busy ? "Encrypting and verifying…" : "Encrypt & connect account"}
      </button>
    </form> : null}
  </section>;
}
