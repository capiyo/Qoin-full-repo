import { useCallback, useEffect, useState } from "react";
import { discoverQoinBrokerOAuthAccounts, getQoinBrokerOAuthConnections, getQoinBrokerOAuthProviders, revokeQoinBrokerOAuth, startQoinBrokerOAuth } from "@qoin/core";
type Connection = { broker_id: string; status: string; expires_at_ms: number };
type DiscoveredAccount = { broker_id: string; account_id: string; name: string };
export default function BrokerOAuthConnect() {
 const [providers,setProviders]=useState<string[]>([]); const [connections,setConnections]=useState<Connection[]>([]);
 const [busy,setBusy]=useState(""); const [error,setError]=useState(""); const [accounts,setAccounts]=useState<Record<string,DiscoveredAccount[]>>({}); const [notice,setNotice]=useState("");
 const refresh=useCallback(async()=>{const [available,linked]=await Promise.all([getQoinBrokerOAuthProviders(),getQoinBrokerOAuthConnections()]);setProviders(available.items);setConnections(linked.items);},[]);
 useEffect(()=>{const params=new URLSearchParams(window.location.search);if(params.get("broker_oauth")==="connected"){setNotice((params.get("broker_id")||"Broker")+" connected. Discover its accounts below.");window.history.replaceState({},document.title,window.location.pathname+window.location.hash);}void refresh().catch(e=>setError(e instanceof Error?e.message:"Broker authorization could not be loaded."));},[refresh]);
 async function connect(id:string){setBusy(id);setError("");try{const result=await startQoinBrokerOAuth(id);window.location.assign(result.authorization_url);}catch(e){setError(e instanceof Error?e.message:"Broker authorization could not be started.");setBusy("");}}
 async function discover(id:string){setBusy(id);setError("");try{const result=await discoverQoinBrokerOAuthAccounts(id);setAccounts(current=>({...current,[id]:result.items}));}catch(e){setError(e instanceof Error?e.message:"Provider account discovery is not configured for this broker.");}finally{setBusy("");}}
 async function revoke(id:string){setBusy(id);setError("");try{await revokeQoinBrokerOAuth(id);await refresh();}catch(e){setError(e instanceof Error?e.message:"Broker authorization could not be revoked.");}finally{setBusy("");}}
 return <section className="qoin-broker-oauth" aria-label="Broker authorization">
  <div className="qoin-live-trading-heading"><strong>Broker authorization</strong><small>Connect through each broker's official authorization page. Your Funspot sign-in remains the account owner.</small></div>
  {notice?<p role="status">{notice}</p>:null}
  {error?<p className="qoin-live-error" role="alert">{error}</p>:null}
  {providers.length===0?<p>No official OAuth providers are configured on this deployment. Brokers requiring API credentials or MT5 use their separate supported connection method.</p>:providers.map(id=>{const linked=connections.find(x=>x.broker_id===id);return <div className="qoin-live-account-state" key={id}><strong>{id.replace(/[_-]/g," ")}</strong><span>{linked?"Authorized":"Not connected"}</span>{linked?<><button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void discover(id)}>{busy===id?"Loading…":"Discover accounts"}</button><button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void revoke(id)}>{busy===id?"Revoking…":"Disconnect"}</button>{(accounts[id]||[]).map(account=><small key={account.account_id}>{account.name} · {account.account_id}</small>)}</>:<button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void connect(id)}>{busy===id?"Opening…":"Connect"}</button>}</div>;})}
 </section>;
}
