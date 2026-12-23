import { useEffect, useMemo, useState, type FormEvent } from "react";
import {
  connectQoinBrokerAccount,
  getQoinProviderCredentialCatalogue,
  getQoinBrokerCredentialConnections,
  getQoinBrokerAccounts,
  getQoinBrokerAccountPurposeSelections,
  putQoinBrokerAccountPurposeSelection,
  disconnectQoinBrokerAccount,
  verifyQoinBrokerAccount,
  discoverQoinBrokerAccounts,
  getQoinBrokerFundingMethods,
  getQoinBrokerWithdrawalMethods,
  type QoinBrokerFinancialMethodsResponse,
  type QoinBrokerAccount,
  type QoinBrokerAccountPurpose,
  type QoinDiscoveredBrokerAccount,
  type QoinProviderCredentialDescriptor,
  type QoinBrokerCredentialConnection,
} from "@qoin/core";

type Props = { onConnected?: () => void; compact?: boolean; initialProviderId?: string };

export default function BrokerCredentialConnect({ onConnected, compact = false, initialProviderId = "" }: Props) {
  const [providers, setProviders] = useState<QoinProviderCredentialDescriptor[]>([]);
  const [connections, setConnections] = useState<QoinBrokerCredentialConnection[]>([]);
  const [providerId, setProviderId] = useState(initialProviderId);
  const [values, setValues] = useState<Record<string, string>>({});
  const [expanded, setExpanded] = useState(compact);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [success, setSuccess] = useState("");
  const [discovered, setDiscovered] = useState<QoinDiscoveredBrokerAccount[]>([]);
  const [discoveryNotice, setDiscoveryNotice] = useState("");
  const [financialMethods, setFinancialMethods] = useState<Record<string, { funding?: QoinBrokerFinancialMethodsResponse; withdrawals?: QoinBrokerFinancialMethodsResponse; error?: string }>>({});
  const [brokerAccounts, setBrokerAccounts] = useState<QoinBrokerAccount[]>([]);
  const [purposeSelections, setPurposeSelections] = useState<Record<QoinBrokerAccountPurpose, string[]>>({
    live_trading: [], backtest_data: [], market_data: [], portfolio_reporting: [], funding: [], withdrawal: [],
  });

  useEffect(() => {
    let active = true;
    void getQoinBrokerCredentialConnections().then(result => {
      if (active) setConnections(result.connections.filter(item => item.status === "active"));
    }).catch(() => undefined);
    void Promise.all([getQoinBrokerAccounts(), getQoinBrokerAccountPurposeSelections()]).then(([accounts, selections]) => {
      if (!active) return;
      setBrokerAccounts(accounts.items);
      setPurposeSelections(current => {
        const next = { ...current };
        for (const item of selections.items) {
          if (item.purpose in next) next[item.purpose] = item.accounts.map(account => account.broker_id + ":" + account.account_id);
        }
        return next;
      });
    }).catch(() => undefined);
    void getQoinProviderCredentialCatalogue().then(result => {
      if (!active) return;
      setProviders(result.providers);
      const first = result.providers[0];
      setProviderId(current => initialProviderId || current || first?.provider_id || "");
      const preferred = result.providers.find(provider => provider.provider_id === initialProviderId) || first;
      if ((!providerId || initialProviderId) && preferred?.environments.length) setValues({ environment: preferred.environments[0] });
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

  async function refreshPurposeAccounts() {
    const [accounts, selections] = await Promise.all([
      getQoinBrokerAccounts(),
      getQoinBrokerAccountPurposeSelections(),
    ]);
    setBrokerAccounts(accounts.items);
    setPurposeSelections(current => {
      const next = { ...current };
      for (const item of selections.items) {
        if (item.purpose in next) next[item.purpose] = item.accounts.map(account => account.broker_id + ":" + account.account_id);
      }
      return next;
    });
  }

  function togglePurposeAccount(purpose: QoinBrokerAccountPurpose, key: string, checked: boolean) {
    setPurposeSelections(current => ({
      ...current,
      [purpose]: checked
        ? [...current[purpose].filter(value => value !== key), key]
        : current[purpose].filter(value => value !== key),
    }));
  }

  async function savePurposeSelection(purpose: QoinBrokerAccountPurpose) {
    setBusy(true);
    setError("");
    setSuccess("");
    try {
      const accounts = purposeSelections[purpose].map(key => {
        const separator = key.indexOf(":");
        return { broker_id: key.slice(0, separator), account_id: key.slice(separator + 1) };
      });
      const result = await putQoinBrokerAccountPurposeSelection(purpose, accounts);
      setSuccess(purpose.replaceAll("_", " ") + " account selection saved (" + result.accounts.length + ").");
      await refreshPurposeAccounts();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Account selection could not be saved.");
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
      setSuccess(result.verification_scope === "market_data"
        ? "Market-data access verified for " + brokerId + " · " + accountId + ". Read-only scanner data is available; trading remains unverified and disabled."
        : result.trading_enabled
          ? "Provider verified " + brokerId + " · " + accountId + ". Scanner selection is available subject to funding and risk gates."
          : "Provider verified " + brokerId + " · " + accountId + ", but trading is disabled at the broker.");
      await onConnected?.();
      await refreshPurposeAccounts();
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
      await refreshPurposeAccounts();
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
        accountVerificationNotice = verification.verification_scope === "market_data"
          ? " Market-data access verified; read-only scanner data is available, but trading remains unverified and disabled."
          : verification.trading_enabled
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
      await refreshPurposeAccounts();
      onConnected?.();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Broker credentials could not be verified.");
    } finally {
      setBusy(false);
    }
  }

  return <section className="qoin-exness-connect qoin-provider-credential-connect">
    <div className="qoin-exness-connect-heading">
      <div><strong>{compact ? (selected?.display_name || selected?.provider_id || "Broker") + " account" : "Connect broker account"}</strong><small>{compact ? "Enter the credentials requested by this provider." : "Choose a provider and enter credentials. Fields are supplied by the provider catalogue."}</small></div>
      {!compact ? <button type="button" className="qoin-live-review-button" onClick={() => setExpanded(value => !value)} aria-expanded={expanded}>{expanded ? "Close" : "Connect broker"}</button> : null}
    </div>
    {success ? <p className="qoin-exness-connect-success" role="status">{success}</p> : null}
    {!compact ? <div className="qoin-exness-connect-security">
      <button type="button" disabled={busy} onClick={() => void refreshDiscovery()}>{busy ? "Checking providers…" : "Refresh linked account inventory"}</button>
      {discoveryNotice ? <small role="status">{discoveryNotice}</small> : null}
      {discovered.map(account => <div key={account.broker_id + ":" + account.account_id}>
        <span>{account.broker_id} · {account.display_name || account.account_id} · {account.environment}</span>
        <small>{account.account_currency || "Currency not supplied"} · linked account; verification required</small>
        <button type="button" disabled={busy} onClick={() => void verify(account.broker_id, account.account_id)}>Verify account</button>
      </div>)}
    </div> : null}
    {!compact ? <div className="qoin-exness-connect-security">
      <strong>Purpose-specific account selection</strong>
      <small>Each purpose has its own account set. Market data can use separately verified read-only provider access. Live trading requires a fully verified, healthy live account with trading enabled. Backtest data selection never authorizes live orders.</small>
      {([
        ["market_data", "Market data"], ["live_trading", "Live trading"],
        ["backtest_data", "Backtest data"], ["portfolio_reporting", "Portfolio reporting"],
        ["funding", "Funding"], ["withdrawal", "Withdrawals"],
      ] as const).map(([purpose, label]) => <div key={purpose}>
        <strong>{label}</strong>
        {brokerAccounts.filter(account => {
          const fullyVerified = account.status === "active" && account.account_verified && account.provider_account_healthy;
          const readOnlyVerified = account.market_data_verified
            && (account.status === "active" || account.status === "pending_verification");
          const eligible = purpose === "market_data" ? Boolean(fullyVerified || readOnlyVerified) : Boolean(fullyVerified);
          return eligible
            && (!["live_trading", "funding", "withdrawal"].includes(purpose) || account.account_type === "live")
            && (purpose !== "live_trading" || account.trading_enabled);
        }).map(account => {
          const key = account.broker_id + ":" + account.account_id;
          return <label key={key} style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <input type="checkbox" checked={purposeSelections[purpose].includes(key)} disabled={busy}
              onChange={event => togglePurposeAccount(purpose, key, event.target.checked)} />
            <span>{account.broker_id} · {account.account_name || account.account_id} · {account.account_type}</span>
          </label>;
        })}
        <button type="button" disabled={busy} onClick={() => void savePurposeSelection(purpose)}>Save {label.toLowerCase()} accounts</button>
      </div>)}
    </div> : null}
    {!compact && connections.length ? <div className="qoin-exness-connect-security">
      <strong>Connected accounts</strong>
      {connections.map(connection => {
        const key = connection.broker_id + ":" + connection.account_id;
        const financial = financialMethods[key];
        return <div key={key}>
          <span>{connection.broker_id} · {connection.account_id}</span>
          <button type="button" disabled={busy} onClick={() => void verify(connection.broker_id, connection.account_id)}>Verify account</button>
          <button type="button" disabled={busy} onClick={() => void refreshFinancialMethods(connection.broker_id, connection.account_id)}>View funding & withdrawal methods</button>
          <button type="button" disabled={busy} onClick={() => void disconnect(connection.broker_id, connection.account_id)}>Disconnect</button>
          {financial ? <div>
            {financial.error ? <small role="status">{financial.error}</small> : null}
            {(["funding", "withdrawals"] as const).map(kind => {
              const result = financial[kind];
              return result ? <div key={kind}>
                <strong>{kind === "funding" ? "Funding methods" : "Withdrawal methods"}</strong>
                {result.methods.length ? result.methods.map(item => <small key={item.method_id}>{item.display_name} · {item.currency}{item.requires_manual_completion ? " · manual completion" : ""}</small>) : <small>No supported methods returned by this provider.</small>}
                <small>{result.message}</small>
              </div> : null;
            })}
          </div> : null}
        </div>;
      })}
    </div> : null}
    {expanded ? <form onSubmit={event => void submit(event)} className="qoin-exness-connect-form">
      <p className="qoin-exness-connect-security">Credentials are encrypted in this browser before upload. Qoin stores only the encrypted envelope. Never paste broker secrets into chat.</p>
      {!compact ? <label>Provider
        <select value={providerId} onChange={event => {
          const next = providers.find(provider => provider.provider_id === event.target.value);
          setProviderId(event.target.value);
          setValues(next?.environments.length ? { environment: next.environments[0] } : {});
          setError("");
        }}>
          {providers.map(provider => <option key={provider.provider_id} value={provider.provider_id}>{provider.display_name}</option>)}
        </select>
      </label> : null}
      {selected?.environments.length ? <label>Trading environment
        <select value={values.environment || selected.environments[0]} onChange={event => update("environment", event.target.value)}>
          {selected.environments.map(environment => <option key={environment} value={environment}>{environment.toUpperCase()}</option>)}
        </select>
      </label> : null}
      {selected?.fields.map(field => <label key={field.key}>{field.label}
        <input type={field.input_type} autoComplete={field.secret ? "new-password" : "off"}
          value={values[field.key] || ""} onChange={event => update(field.key, event.target.value)}
          required={field.required} maxLength={field.key === "private_signing_key" ? 8192 : 4096} />
      </label>)}
      {error ? <p className="qoin-live-error" role="alert">{error}</p> : null}
      <button type="submit" disabled={busy || !selected || selected.fields.some(field => field.required && !values[field.key]?.trim())}>
        {busy ? "Encrypting and verifying…" : "Encrypt & connect account"}
      </button>
    </form> : null}
  </section>;
}
