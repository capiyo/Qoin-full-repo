import React, { useEffect, useMemo, useState } from "react";
import { ActivityIndicator, Pressable, ScrollView, View, Switch, StyleSheet, TextInput } from "react-native";
import { Text } from "../components/Typography";
import { SafeAreaView } from "react-native-safe-area-context";
import { colors } from "../theme";
import {
  getQoinBrokerAccounts,
  getQoinBrokerAccountPurposeSelections,
  getQoinProviderCredentialCatalogue,
  getQoinBrokerCredentialConnections,
  connectQoinBrokerAccountNative,
  disconnectQoinBrokerAccount,
  putQoinBrokerAccountPurposeSelection,
  discoverQoinBrokerAccounts,
  verifyQoinBrokerAccount,
  getQoinTradingPreferences,
  saveQoinTradingPreferences,
  getQoinTradingSessions,
  startQoinTradingSession,
  commandQoinTradingSession,
  type QoinTradingSession,
  type QoinLiveAccountExecutionSession,
  type QoinTradingPreferences,
  type QoinBrokerAccountPurpose,
  type QoinProviderCredentialDescriptor,
  type QoinBrokerCredentialConnection,
} from "@qoin/core";

export function SettingsScreen() {
  const [riskWarnings, setRiskWarnings] = useState(true);
  const [confirmOrders, setConfirmOrders] = useState(true);
  const [preferences, setPreferences] = useState<QoinTradingPreferences | null>(null);
  const [accounts, setAccounts] = useState<Array<{
    account_id: string; broker_id: string; account_name: string; account_type: string;
    base_currency: string; status: string; trading_enabled: boolean;
    account_verified?: boolean; market_data_verified?: boolean;
    market_data_verified_at_ms?: number; market_data_instrument_count?: number;
    provider_account_healthy?: boolean; environment?: string;
  }>>([]);
  const [discoveryStatus, setDiscoveryStatus] = useState("");
  const [purposeSelections, setPurposeSelections] = useState<Record<QoinBrokerAccountPurpose, string[]>>({
    market_data: [], backtest_data: [], live_trading: [],
    funding: [], withdrawal: [], portfolio_reporting: [],
  });
  const [discoveryBusy, setDiscoveryBusy] = useState(false);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState("Loading authorized broker subaccounts…");
  const [liveSession, setLiveSession] = useState<QoinTradingSession | null>(null);
  const [accountLiveSessions, setAccountLiveSessions] = useState<QoinLiveAccountExecutionSession[]>([]);
  const [sessionBusy, setSessionBusy] = useState(false);
  const [sessionMessage, setSessionMessage] = useState("Checking backend trading session…");
  const [credentialProviders, setCredentialProviders] = useState<QoinProviderCredentialDescriptor[]>([]);
  const [credentialConnections, setCredentialConnections] = useState<QoinBrokerCredentialConnection[]>([]);
  const [credentialProviderId, setCredentialProviderId] = useState("");
  const [credentialValues, setCredentialValues] = useState<Record<string, string>>({});
  const [credentialBusy, setCredentialBusy] = useState(false);
  const [credentialStatus, setCredentialStatus] = useState("");

  useEffect(() => {
    let active = true;
    Promise.all([getQoinTradingPreferences(), getQoinBrokerAccounts(), getQoinBrokerAccountPurposeSelections()])
      .then(([saved, brokerResult, purposeResult]) => {
        if (!active) return;
        const eligible = brokerResult.items.filter(account =>
          account.account_type === "live" && account.status === "active" && account.trading_enabled
          && account.account_verified === true && account.provider_account_healthy === true);
        const eligibleKeys = new Set(eligible.map(account => account.broker_id + ":" + account.account_id));
        const persistedLiveSelection = purposeResult.items.find(item => item.purpose === "live_trading");
        const selected = persistedLiveSelection
          ? persistedLiveSelection.accounts.map(account => account.broker_id + ":" + account.account_id)
              .filter(key => eligibleKeys.has(key))
          : saved.selected_account_ids === undefined ? undefined
            : saved.selected_account_ids.map(id => {
                if (id.includes(":")) return eligibleKeys.has(id) ? id : "";
                const matches = eligible.filter(account => account.account_id === id);
                return matches.length === 1 ? matches[0].broker_id + ":" + matches[0].account_id : "";
              }).filter(Boolean);
        // Never silently opt every linked account into live execution.
        // Users must explicitly select each exact live subaccount.
        const selectedAccounts = selected ?? [];
        setAccounts(brokerResult.items);
        setPurposeSelections(current => {
          const next = { ...current };
          for (const item of purposeResult.items) {
            if (item.purpose in next) next[item.purpose] = item.accounts.map(account => account.broker_id + ":" + account.account_id);
          }
          return next;
        });
        setPreferences({
          ...saved,
          selected_broker_ids: Array.from(new Set([
            ...saved.selected_broker_ids, ...selectedAccounts.map(key => key.split(":", 1)[0]),
          ])),
          selected_account_ids: selectedAccounts,
        });
        setStatus("No live account is selected by default. Choose each exact, verified and healthy live subaccount.");
      })
      .catch(error => {
        if (active) setStatus(error instanceof Error ? error.message : "Trading settings could not be loaded.");
      })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, []);

  useEffect(() => {
    let active = true;
    const refresh = async () => {
      try {
        const result = await getQoinTradingSessions();
        if (active) setLiveSession(result.items[0] ?? null);
        if (active) setAccountLiveSessions(result.account_sessions ?? []);
        if (active) setSessionMessage(result.items[0]
          ? "Backend state synchronized."
          : "No live trading session is currently configured.");
      } catch (error) {
        if (active) setSessionMessage(error instanceof Error ? error.message : "Could not synchronize backend session state.");
      }
    };
    void refresh();
    const timer = setInterval(() => { void refresh(); }, 5000);
    return () => { active = false; clearInterval(timer); };
  }, []);

  useEffect(() => {
    let active = true;
    void getQoinProviderCredentialCatalogue().then(result => {
      if (!active) return;
      setCredentialProviders(result.providers);
      const first = result.providers[0];
      if (first) {
        setCredentialProviderId(first.provider_id);
        setCredentialValues(first.environments.length ? { environment: first.environments[0] } : {});
      }
    }).catch(error => {
      if (active) setCredentialStatus(error instanceof Error ? error.message : "Broker credential catalogue is unavailable.");
    });
    void getQoinBrokerCredentialConnections().then(result => {
      if (active) setCredentialConnections(result.connections.filter(item => item.status === "active"));
    }).catch(() => undefined);
    return () => { active = false; };
  }, []);

  const selectedCredentialProvider = useMemo(
    () => credentialProviders.find(provider => provider.provider_id === credentialProviderId),
    [credentialProviders, credentialProviderId],
  );

  function updateCredentialValue(key: string, value: string) {
    setCredentialValues(current => ({ ...current, [key]: value }));
  }

  async function refreshCredentialConnections() {
    const [connectionsResult, accountsResult] = await Promise.all([
      getQoinBrokerCredentialConnections(),
      getQoinBrokerAccounts(),
    ]);
    setCredentialConnections(connectionsResult.connections.filter(item => item.status === "active"));
    setAccounts(accountsResult.items);
  }

  async function connectMobileBroker() {
    if (!selectedCredentialProvider) return;
    setCredentialBusy(true);
    setCredentialStatus("Sending credentials over the authenticated HTTPS connection for immediate server-side sealing…");
    try {
      const result = await connectQoinBrokerAccountNative(selectedCredentialProvider.provider_id, credentialValues);
      setCredentialValues(selectedCredentialProvider.environments.length
        ? { environment: selectedCredentialProvider.environments[0] } : {});
      setCredentialStatus("Connected " + result.account_name + " · " + result.account_type.toUpperCase()
        + ". Credentials were encrypted before persistence. Provider verification and account-purpose selection remain separate.");
      try {
        await refreshCredentialConnections();
      } catch {
        setCredentialStatus(current => current + " The credential connection is saved; account inventory refresh is pending.");
      }
      try {
        const verification = await verifyQoinBrokerAccount(result.broker_id, result.account_id);
        setCredentialStatus(current => current + (verification.verification_scope === "market_data"
          ? " Read-only market-data access verified; live trading remains disabled."
          : verification.trading_enabled
            ? " Provider account verified; live trading remains subject to purpose, risk and release gates."
            : " Provider reports trading disabled."));
        await refreshCredentialConnections();
      } catch {
        setCredentialStatus(current => current + " Provider verification is still pending; live trading remains locked.");
      }
    } catch (error) {
      setCredentialValues(selectedCredentialProvider.environments.length
        ? { environment: selectedCredentialProvider.environments[0] } : {});
      setCredentialStatus(error instanceof Error ? error.message : "Broker credentials could not be connected.");
    } finally {
      setCredentialBusy(false);
    }
  }

  async function disconnectMobileBroker(connection: QoinBrokerCredentialConnection) {
    setCredentialBusy(true);
    try {
      await disconnectQoinBrokerAccount(connection.broker_id, connection.account_id);
      await refreshCredentialConnections();
      setCredentialStatus(connection.broker_id + " account disconnected and its trading authority revoked.");
    } catch (error) {
      setCredentialStatus(error instanceof Error ? error.message : "Broker account could not be disconnected.");
    } finally {
      setCredentialBusy(false);
    }
  }


  async function startLiveSession() {
    if (!preferences || sessionBusy) return;
    const selectedKeys = purposeSelections.live_trading;
    const selectedInstruments = preferences.selected_instruments.filter(Boolean);
    const selectedAccounts = selectedKeys.map(key => {
      const separator = key.indexOf(":");
      return { broker_id: key.slice(0, separator), account_id: key.slice(separator + 1) };
    });
    const eligible = selectedAccounts.length > 0 && selectedAccounts.every(selected => accounts.some(account =>
      account.broker_id === selected.broker_id && account.account_id === selected.account_id
      && account.account_type === "live" && account.status === "active" && account.trading_enabled
      && account.account_verified === true && account.provider_account_healthy === true));
    if (!eligible || selectedInstruments.length === 0) {
      setSessionMessage("Select and save at least one verified, healthy live-trading account and one instrument before requesting a session.");
      return;
    }
    setSessionBusy(true);
    setSessionMessage("Requesting an owner-authenticated backend live session. Backend release and risk gates remain authoritative…");
    try {
      const result = await startQoinTradingSession({
        selected_broker_ids: Array.from(new Set(selectedAccounts.map(account => account.broker_id))),
        selected_account_ids: selectedAccounts.map(account => account.broker_id + ":" + account.account_id),
        selected_instruments: selectedInstruments,
        scanner_instrument_scope: preferences.scanner_instrument_scope,
      });
      const current = await getQoinTradingSessions();
      setLiveSession(current.items[0] ?? result.session);
      setAccountLiveSessions(current.account_sessions ?? []);
      setSessionMessage(result.accepted
        ? "Backend accepted the live-session request. Order dispatch remains subject to server-side funding, capability, risk, protection, reconciliation and release gates."
        : result.message || "Backend did not accept the live-session request.");
    } catch (error) {
      setSessionMessage(error instanceof Error ? error.message : "Live session request was rejected; backend safeguards remain in force.");
    } finally {
      setSessionBusy(false);
    }
  }

  async function sendSessionCommand(command: "pause" | "resume" | "stop" | "emergency_stop") {
    setSessionBusy(true);
    try {
      const result = await commandQoinTradingSession(command);
      setSessionMessage(command === "emergency_stop"
        ? "Emergency stop requested. The owner execution kill switch is engaged."
        : command.charAt(0).toUpperCase() + command.slice(1) + " requested. Waiting for backend confirmation.");
      const current = await getQoinTradingSessions();
      setLiveSession(current.items[0] ?? null);
      setAccountLiveSessions(current.account_sessions ?? []);
    } catch (error) {
      setSessionMessage(error instanceof Error ? error.message : "Session command failed.");
    } finally {
      setSessionBusy(false);
    }
  }

  async function refreshLinkedAccounts() {
    setDiscoveryBusy(true);
    setDiscoveryStatus("Refreshing provider inventory for already-linked accounts…");
    try {
      const discovery = await discoverQoinBrokerAccounts();
      const brokerResult = await getQoinBrokerAccounts();
      setAccounts(brokerResult.items);
      setDiscoveryStatus(
        discovery.items.length + " linked provider account(s) returned. "
        + discovery.unsupported.length + " provider(s) unsupported; "
        + discovery.failed.length + " provider(s) failed. Discovery does not verify accounts."
      );
    } catch (error) {
      setDiscoveryStatus(error instanceof Error ? error.message : "Account inventory refresh failed.");
    } finally {
      setDiscoveryBusy(false);
    }
  }

  async function verifyAccount(brokerId: string, accountId: string) {
    setDiscoveryBusy(true);
    setDiscoveryStatus("Verifying the selected provider account against a fresh account snapshot…");
    try {
      const result = await verifyQoinBrokerAccount(brokerId, accountId);
      const brokerResult = await getQoinBrokerAccounts();
      setAccounts(brokerResult.items);
      setDiscoveryStatus(result.verified
        ? (result.verification_scope === "market_data"
          ? "Read-only market-data access verified. Scanner data is available; trading remains unverified and disabled."
          : result.trading_enabled
            ? "Provider account verified. Scanner selection remains subject to funding and risk gates."
            : "Provider account verified, but the broker reports trading disabled.")
        : "Provider account verification did not pass. Live trading remains locked.");
    } catch (error) {
      setDiscoveryStatus(error instanceof Error ? error.message : "Provider account verification failed; live trading remains locked.");
    } finally {
      setDiscoveryBusy(false);
    }
  }

  const eligibleAccounts = useMemo(
    () => accounts.filter(account => account.account_type === "live" && account.status === "active"
      && account.trading_enabled && account.account_verified === true && account.provider_account_healthy === true),
    [accounts],
  );
  const brokerIds = useMemo(
    () => Array.from(new Set(eligibleAccounts.map(account => account.broker_id))).sort(),
    [eligibleAccounts],
  );

  function toggleBroker(brokerId: string, checked: boolean) {
    setPreferences(current => {
      if (!current) return current;
      const accountKeys = current.selected_account_ids ?? [];
      const brokerAccounts = eligibleAccounts.filter(account => account.broker_id === brokerId);
      if (checked) return {
        ...current,
        selected_broker_ids: Array.from(new Set([...current.selected_broker_ids, brokerId])),
        selected_account_ids: Array.from(new Set([
          ...accountKeys, ...brokerAccounts.map(account => brokerId + ":" + account.account_id),
        ])),
      };
      return {
        ...current,
        selected_broker_ids: current.selected_broker_ids.filter(id => id !== brokerId),
        selected_account_ids: accountKeys.filter(key =>
          !brokerAccounts.some(account => key === brokerId + ":" + account.account_id),
        ),
      };
    });
  }

  function toggleAccount(account: (typeof accounts)[number], checked: boolean) {
    const key = account.broker_id + ":" + account.account_id;
    setPreferences(current => {
      if (!current) return current;
      const accountKeys = current.selected_account_ids ?? [];
      const next = checked ? Array.from(new Set([...accountKeys, key])) : accountKeys.filter(value => value !== key);
      const hasBrokerAccount = eligibleAccounts.some(candidate =>
        candidate.broker_id === account.broker_id && next.includes(candidate.broker_id + ":" + candidate.account_id),
      );
      return {
        ...current,
        selected_account_ids: next,
        selected_broker_ids: hasBrokerAccount
          ? Array.from(new Set([...current.selected_broker_ids, account.broker_id]))
          : current.selected_broker_ids.filter(id => id !== account.broker_id),
      };
    });
  }

  function togglePurposeAccount(purpose: QoinBrokerAccountPurpose, account: (typeof accounts)[number], checked: boolean) {
    const key = account.broker_id + ":" + account.account_id;
    const updateSelection = (current: string[]) => checked
      ? Array.from(new Set([...current, key]))
      : current.filter(value => value !== key);
    setPurposeSelections(current => ({ ...current, [purpose]: updateSelection(current[purpose]) }));
    if (purpose === "live_trading") {
      setPreferences(current => {
        if (!current) return current;
        const selected = updateSelection(current.selected_account_ids ?? []);
        const brokers = Array.from(new Set(selected.map(value => value.slice(0, value.indexOf(":")))));
        return { ...current, selected_account_ids: selected, selected_broker_ids: brokers };
      });
    }
  }

  async function savePurposeSelection(purpose: QoinBrokerAccountPurpose) {
    setSaving(true);
    setStatus("Saving " + purpose.replace("_", " ") + " account selection…");
    try {
      const selected = purposeSelections[purpose].map(key => {
        const separator = key.indexOf(":");
        return { broker_id: key.slice(0, separator), account_id: key.slice(separator + 1) };
      });
      await putQoinBrokerAccountPurposeSelection(purpose, selected);
      setStatus(purpose.replaceAll("_", " ") + " account selection saved. Other purposes remain unchanged.");
    } catch (error) {
      setStatus(error instanceof Error ? error.message : "Purpose account selection could not be saved.");
    } finally {
      setSaving(false);
    }
  }

  async function saveSettings() {
    if (!preferences || (preferences.selected_account_ids ?? []).length === 0) return;
    setSaving(true);
    setStatus("Saving exact broker account selection…");
    try {
      const saved = await saveQoinTradingPreferences(preferences);
      setPreferences(saved);
      const liveAccounts = (preferences.selected_account_ids ?? []).map(key => {
        const separator = key.indexOf(":");
        return { broker_id: key.slice(0, separator), account_id: key.slice(separator + 1) };
      });
      await putQoinBrokerAccountPurposeSelection("live_trading", liveAccounts);
      setPurposeSelections(current => ({ ...current, live_trading: preferences.selected_account_ids ?? [] }));
      setStatus("Trading settings and the independent live-trading account selection were saved.");
    } catch (error) {
      setStatus(error instanceof Error ? error.message : "Trading settings could not be saved.");
    } finally {
      setSaving(false);
    }
  }

  return (
    <SafeAreaView style={styles.screen}>
      <ScrollView contentContainerStyle={styles.content}>
      <Text style={styles.title}>Settings</Text>
      <View style={styles.section}>
        <Text style={styles.sectionTitle}>Connect a broker account</Text>
        <Text style={styles.hint}>Enter credentials for your own provider account. Native credentials are sent only over HTTPS and immediately sealed by Qoin before encrypted storage. They are never added to deployment environment variables.</Text>
        <View style={styles.row}>
          <View style={styles.accountText}>
            <Text style={styles.label}>Provider</Text>
            <Text style={styles.hint}>{selectedCredentialProvider?.display_name ?? "Loading supported providers…"}</Text>
          </View>
        </View>
        {credentialProviders.map(provider => (
          <Pressable key={provider.provider_id} disabled={credentialBusy}
            onPress={() => {
              setCredentialProviderId(provider.provider_id);
              setCredentialValues(provider.environments.length ? { environment: provider.environments[0] } : {});
              setCredentialStatus("");
            }}
            style={({ pressed }) => [styles.row, pressed && { opacity: 0.75 }]}>
            <View style={styles.accountText}>
              <Text style={styles.label}>{provider.display_name}</Text>
              <Text style={styles.hint}>{provider.provider_id === credentialProviderId ? "Selected provider" : "Tap to select"}</Text>
            </View>
            {provider.provider_id === credentialProviderId ? <Text style={styles.connectedText}>Selected</Text> : null}
          </Pressable>
        ))}
        {selectedCredentialProvider?.environments.length ? (
          <View style={styles.fieldGroup}>
            <Text style={styles.label}>Environment</Text>
            <View style={styles.environmentRow}>
              {selectedCredentialProvider.environments.map(environment => (
                <Pressable key={environment} disabled={credentialBusy}
                  onPress={() => updateCredentialValue("environment", environment)}
                  style={[styles.environmentChoice, credentialValues.environment === environment && styles.environmentChoiceActive]}>
                  <Text style={styles.environmentChoiceText}>{environment.toUpperCase()}</Text>
                </Pressable>
              ))}
            </View>
          </View>
        ) : null}
        {selectedCredentialProvider?.fields.map(field => (
          <View key={field.key} style={styles.fieldGroup}>
            <Text style={styles.label}>{field.label}{field.required ? " *" : ""}</Text>
            <TextInput
              value={credentialValues[field.key] ?? ""}
              onChangeText={value => updateCredentialValue(field.key, value)}
              placeholder={field.label}
              placeholderTextColor={colors.textMuted}
              secureTextEntry={field.secret || field.input_type === "password"}
              autoCapitalize="none"
              autoCorrect={false}
              editable={!credentialBusy}
              style={styles.credentialInput}
            />
          </View>
        ))}
        <Pressable accessibilityRole="button" disabled={credentialBusy || !selectedCredentialProvider
          || selectedCredentialProvider.fields.some(field => field.required && !credentialValues[field.key]?.trim())}
          onPress={() => void connectMobileBroker()}
          style={({ pressed }) => [styles.saveButton, pressed && styles.saveButtonPressed,
            (credentialBusy || !selectedCredentialProvider
              || selectedCredentialProvider.fields.some(field => field.required && !credentialValues[field.key]?.trim())) && styles.saveButtonDisabled]}>
          {credentialBusy ? <ActivityIndicator color={colors.bgPrimary} /> : <Text style={styles.saveButtonText}>Encrypt & connect broker</Text>}
        </Pressable>
        {credentialStatus ? <Text style={styles.hint}>{credentialStatus}</Text> : null}
        {credentialConnections.length ? (
          <View style={styles.section}>
            <Text style={styles.sectionTitle}>Connected broker credentials</Text>
            {credentialConnections.map(connection => (
              <View key={connection.broker_id + ":" + connection.account_id} style={styles.row}>
                <View style={styles.accountText}>
                  <Text style={styles.label}>{connection.broker_id.toUpperCase()}</Text>
                  <Text style={styles.hint}>{connection.account_id} · encrypted connection active</Text>
                </View>
                <Pressable accessibilityRole="button" disabled={credentialBusy}
                  onPress={() => void disconnectMobileBroker(connection)}>
                  <Text style={styles.emergencyText}>Disconnect</Text>
                </Pressable>
              </View>
            ))}
          </View>
        ) : null}
      </View>
      <View style={styles.card}>
        <View style={styles.row}>
          <View style={{ flex: 1 }}>
            <Text style={styles.label}>Risk limit warnings</Text>
            <Text style={styles.hint}>Warn when a position nears its risk limit.</Text>
          </View>
          <Switch
            value={riskWarnings}
            onValueChange={setRiskWarnings}
            trackColor={{ false: colors.border, true: colors.accentCyan }}
            thumbColor={colors.white}
          />
        </View>
        <View style={styles.row}>
          <View style={{ flex: 1 }}>
            <Text style={styles.label}>Confirm before placing orders</Text>
            <Text style={styles.hint}>Adds a confirmation step to orders.</Text>
          </View>
          <Switch
            value={confirmOrders}
            onValueChange={setConfirmOrders}
            trackColor={{ false: colors.border, true: colors.accentCyan }}
            thumbColor={colors.white}
          />
        </View>
      </View>
      <View style={styles.section}>
        <Text style={styles.sectionTitle}>Broker account inventory</Text>
        <Text style={styles.hint}>Refresh only enumerates accounts already linked to your signed-in profile. It does not link or verify accounts.</Text>
        <Pressable accessibilityRole="button" disabled={loading || discoveryBusy}
          onPress={refreshLinkedAccounts}
          style={({ pressed }) => [styles.saveButton, pressed && styles.saveButtonPressed, (loading || discoveryBusy) && styles.saveButtonDisabled]}>
          {discoveryBusy ? <ActivityIndicator color={colors.bgPrimary} /> : <Text style={styles.saveButtonText}>Refresh linked account inventory</Text>}
        </Pressable>
        {discoveryStatus ? <Text style={styles.hint}>{discoveryStatus}</Text> : null}
        <Text style={styles.sectionTitle}>Linked accounts requiring verification</Text>
        {accounts.filter(account => account.account_verified !== true || account.provider_account_healthy !== true || account.account_type !== "live").map(account => (
          <View key={"verify:" + account.broker_id + ":" + account.account_id} style={styles.row}>
            <View style={styles.accountText}>
              <Text style={styles.label}>{account.account_name || account.account_id}</Text>
              <Text style={styles.hint}>{account.broker_id.toUpperCase()} · {account.account_type} · {account.account_id}</Text>
              <Text style={styles.hint}>{account.account_type !== "live" ? "Demo, paper and test accounts cannot be selected for live trading."
                : account.account_verified !== true ? "Not eligible until provider verification succeeds."
                : "Provider account health is not currently verified; live trading remains locked."}</Text>
            </View>
            <Pressable accessibilityRole="button" disabled={discoveryBusy}
              onPress={() => void verifyAccount(account.broker_id, account.account_id)}>
              <Text style={styles.verifyText}>Verify</Text>
            </Pressable>
          </View>
        ))}
        <Text style={styles.sectionTitle}>Scanner broker accounts</Text>
        <Text style={styles.hint}>Choose which linked broker subaccounts are included. Only verified, active and broker-enabled accounts are eligible.</Text>
        {loading ? <ActivityIndicator color={colors.accentCyan} /> : null}
        {!loading && brokerIds.length === 0 ? <Text style={styles.hint}>No active, trading-enabled broker accounts are linked yet.</Text> : null}
        {brokerIds.map(brokerId => {
          const brokerAccounts = eligibleAccounts.filter(account => account.broker_id === brokerId);
          const selected = preferences?.selected_account_ids ?? [];
          const selectedCount = brokerAccounts.filter(account => selected.includes(brokerId + ":" + account.account_id)).length;
          return <View key={brokerId} style={styles.row}>
            <View style={styles.accountText}>
              <Text style={styles.label}>{brokerId}</Text>
              <Text style={styles.hint}>{selectedCount} of {brokerAccounts.length} subaccounts selected</Text>
            </View>
            <Switch
              value={preferences?.selected_broker_ids.includes(brokerId) ?? false}
              onValueChange={value => toggleBroker(brokerId, value)}
              trackColor={{ false: colors.border, true: colors.accentCyan }}
              thumbColor={colors.white}
              disabled={!preferences || loading}
            />
          </View>;
        })}
        <Text style={styles.sectionTitle}>Exact subaccounts</Text>
        {eligibleAccounts.filter(account => preferences?.selected_broker_ids.includes(account.broker_id)).map(account => {
          const key = account.broker_id + ":" + account.account_id;
          return <View key={key} style={styles.row}>
            <View style={styles.accountText}>
              <Text style={styles.label}>{account.account_name || account.account_id}</Text>
              <Text style={styles.hint}>{account.broker_id.toUpperCase()} · {account.account_type} · {account.base_currency}</Text>
              <Text style={styles.hint}>{account.account_id}</Text>
              <Text style={styles.hint}>{account.account_verified ? "Provider verified" : "Verification required"}{account.environment ? " · " + account.environment : ""}</Text>
              {!account.account_verified ? <Pressable accessibilityRole="button" disabled={discoveryBusy}
                onPress={() => void verifyAccount(account.broker_id, account.account_id)}>
                <Text style={styles.verifyText}>Verify account</Text>
              </Pressable> : null}
            </View>
            <Switch
              value={(preferences?.selected_account_ids ?? []).includes(key)}
              onValueChange={value => toggleAccount(account, value)}
              trackColor={{ false: colors.border, true: colors.accentCyan }}
              thumbColor={colors.white}
              disabled={!preferences || loading}
            />
          </View>;
        })}
        <Text style={styles.hint}>{(preferences?.selected_account_ids ?? []).length} exact subaccounts selected.</Text>
        <Pressable
          accessibilityRole="button"
          disabled={!preferences || loading || saving || (preferences.selected_account_ids ?? []).length === 0}
          onPress={saveSettings}
          style={({ pressed }) => [styles.saveButton, pressed && styles.saveButtonPressed,
            (!preferences || loading || saving || (preferences.selected_account_ids ?? []).length === 0) && styles.saveButtonDisabled]}
        >
          {saving ? <ActivityIndicator color={colors.bgPrimary} /> : <Text style={styles.saveButtonText}>Save trading settings</Text>}
        </Pressable>
        <View style={styles.section}>
          <Text style={styles.sectionTitle}>Backend live trading session</Text>
          <Text style={styles.hint}>Trading runs on Qoin's backend, not on this phone. Closing the app or losing connectivity does not send a stop command.</Text>
          <Text style={styles.label}>Backend status: {liveSession?.status ?? "STOPPED"}</Text>
          <Text style={styles.hint}>Desired state: {liveSession?.desired_state ?? "stopped"} · Generation: {liveSession?.generation ?? 0}</Text>
          <Text style={styles.hint}>Last worker heartbeat: {liveSession?.heartbeat_at_ms ? new Date(liveSession.heartbeat_at_ms).toLocaleString() : "Not yet reported"}</Text>
          <Text style={styles.hint}>Last backend update: {liveSession?.updated_at_ms ? new Date(liveSession.updated_at_ms).toLocaleString() : "Not available"}</Text>
          <Text style={styles.label}>Account execution sessions</Text>
          {accountLiveSessions.length > 0 ? accountLiveSessions.map(item => (
            <View key={item.owner_uid + ":" + item.broker_id + ":" + item.account_id + ":" + item.instrument_id} style={styles.row}>
              <View style={styles.accountText}>
                <Text style={styles.label}>{item.broker_id.toUpperCase()} · {item.account_id}</Text>
                <Text style={styles.hint}>{item.instrument_id} · {item.session_state} · generation {item.session_generation ?? 0}</Text>
                <Text style={styles.hint}>Last server activity: {item.last_seen_at_ms ? new Date(item.last_seen_at_ms).toLocaleString() : "Not yet reported"}</Text>
              </View>
            </View>
          )) : <Text style={styles.hint}>Per-account instrument sessions appear when the server worker has an eligible account Mechanics decision.</Text>}
          <Pressable accessibilityRole="button"
            disabled={sessionBusy || loading || !preferences || liveSession?.desired_state === "running"}
            onPress={() => void startLiveSession()}
            style={({ pressed }) => [styles.saveButton, pressed && styles.saveButtonPressed, (sessionBusy || loading || !preferences || liveSession?.desired_state === "running") && styles.saveButtonDisabled]}>
            {sessionBusy ? <ActivityIndicator color={colors.bgPrimary} /> : <Text style={styles.saveButtonText}>Start live trading session</Text>}
          </Pressable>
          <View style={styles.row}>
            <Pressable disabled={sessionBusy || liveSession?.desired_state !== "running"} onPress={() => void sendSessionCommand("pause")}><Text style={styles.verifyText}>Pause</Text></Pressable>
            <Pressable disabled={sessionBusy || !liveSession || liveSession.desired_state !== "paused"} onPress={() => void sendSessionCommand("resume")}><Text style={styles.verifyText}>Resume</Text></Pressable>
            <Pressable disabled={sessionBusy || !liveSession || liveSession.desired_state === "stopped"} onPress={() => void sendSessionCommand("stop")}><Text style={styles.verifyText}>Stop</Text></Pressable>
            <Pressable disabled={sessionBusy || !liveSession || liveSession.desired_state === "stopped"} onPress={() => void sendSessionCommand("emergency_stop")}><Text style={styles.emergencyText}>Emergency stop</Text></Pressable>
          </View>
          <Text style={styles.hint}>{sessionMessage}</Text>
        </View>
        <Text style={styles.sectionTitle}>Independent account purposes</Text>
        <Text style={styles.hint}>Market data, backtesting, live trading, funding, withdrawals and portfolio reporting each have independent account selections. No purpose inherits another selection.</Text>
        {([
          ["market_data", "Market data"],
          ["backtest_data", "Backtest data"],
          ["live_trading", "Live trading"],
          ["funding", "Funding"],
          ["withdrawal", "Withdrawals"],
          ["portfolio_reporting", "Portfolio reporting"],
        ] as const).map(([purpose, label]) => (
          <View key={purpose}>
            <Text style={styles.label}>{label}</Text>
            {accounts.filter(account => {
              const fullyVerified = account.status === "active" && account.account_verified === true
                && account.provider_account_healthy === true;
              const readOnlyVerified = account.market_data_verified === true
                && (account.status === "active" || account.status === "pending_verification");
              const purposeVerified = purpose === "market_data"
                ? fullyVerified || readOnlyVerified
                : fullyVerified;
              return purposeVerified
                && (!["live_trading", "funding", "withdrawal"].includes(purpose) || account.account_type === "live")
                && (purpose !== "live_trading" || account.trading_enabled);
            }).map(account => {
                const key = account.broker_id + ":" + account.account_id;
                return <View key={key} style={styles.row}>
                  <View style={styles.accountText}>
                    <Text style={styles.label}>{account.broker_id} · {account.account_name || account.account_id}</Text>
                    <Text style={styles.hint}>{account.account_type} · {account.environment || "environment unknown"}</Text>
                  </View>
                  <Switch value={purposeSelections[purpose].includes(key)}
                    onValueChange={checked => togglePurposeAccount(purpose, account, checked)}
                    trackColor={{ false: colors.border, true: colors.accentCyan }}
                    thumbColor={colors.white} disabled={saving || loading} />
                </View>;
              })}
            <Pressable accessibilityRole="button" disabled={saving || loading}
              onPress={() => void savePurposeSelection(purpose)}
              style={({ pressed }) => [styles.saveButton, pressed && styles.saveButtonPressed, (saving || loading) && styles.saveButtonDisabled]}>
              <Text style={styles.saveButtonText}>Save {label.toLowerCase()} accounts</Text>
            </Pressable>
          </View>
        ))}
        <Text style={styles.hint}>{status}</Text>
      </View>
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: colors.bgPrimary },
  content: { padding: 16, paddingBottom: 40 },
  title: { color: colors.textPrimary, fontSize: 20, fontWeight: "700", marginBottom: 12 },
  card: { backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 0, padding: 0 },
  row: { flexDirection: "row", alignItems: "center", paddingVertical: 12, borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: colors.border },
  section: { marginTop: 18, paddingTop: 16, borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.border },
  sectionTitle: { color: colors.textPrimary, fontSize: 16, fontWeight: "700", marginTop: 12, marginBottom: 6 },
  accountText: { flex: 1, paddingRight: 12 },
  saveButton: { marginTop: 16, paddingVertical: 13, alignItems: "center", borderRadius: 10, backgroundColor: colors.accentCyan },
  saveButtonPressed: { opacity: 0.85 },
  saveButtonDisabled: { opacity: 0.45 },
  saveButtonText: { color: colors.bgPrimary, fontSize: 14, fontWeight: "700" },
  verifyText: { color: colors.accentCyan, fontSize: 12, fontWeight: "700", marginTop: 6 },
  emergencyText: { color: "#F04438", fontSize: 12, fontWeight: "700", marginTop: 6 },
  label: { color: colors.textPrimary, fontWeight: "600", fontSize: 14 },
  hint: { color: colors.textMuted, fontSize: 12, marginTop: 2 },
  connectedText: { color: "#F0B90B", fontSize: 12, fontWeight: "700" },
  fieldGroup: { marginTop: 12 },
  credentialInput: { marginTop: 6, minHeight: 46, borderWidth: 1, borderColor: colors.border, borderRadius: 8, paddingHorizontal: 12, color: colors.textPrimary, backgroundColor: colors.bgSecondary },
  environmentRow: { flexDirection: "row", flexWrap: "wrap", gap: 8, marginTop: 8 },
  environmentChoice: { borderWidth: 1, borderColor: colors.border, borderRadius: 8, paddingVertical: 8, paddingHorizontal: 12 },
  environmentChoiceActive: { borderColor: colors.accentCyan, backgroundColor: colors.bgSecondary },
  environmentChoiceText: { color: colors.textPrimary, fontSize: 12, fontWeight: "700" },
});
