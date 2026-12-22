import { useCallback, useEffect, useState } from "react";
import { connectIgSessionV3, discoverQoinBrokerOAuthAccounts, getQoinBrokerOAuthConnections, getQoinBrokerOAuthProviders, revokeQoinBrokerOAuth, startQoinBrokerOAuth, verifyQoinBrokerAccount } from "@qoin/core";
type Connection = { broker_id: string; status: string; expires_at_ms: number };
type DiscoveredAccount = { broker_id: string; account_id: string; name: string; account_verified?: boolean; trading_enabled?: boolean; status?: string };
export default function BrokerOAuthConnect({ onConnected }: { onConnected?: () => void | Promise<void> }) {
 const [providers,setProviders]=useState<string[]>([]); const [connections,setConnections]=useState<Connection[]>([]);
 const [busy,setBusy]=useState(""); const [error,setError]=useState(""); const [accounts,setAccounts]=useState<Record<string,DiscoveredAccount[]>>({}); const [notice,setNotice]=useState(""); const [igIdentifier,setIgIdentifier]=useState(""); const [igPassword,setIgPassword]=useState(""); const [igApiKey,setIgApiKey]=useState(""); const [igEnvironment,setIgEnvironment]=useState<"live"|"demo">("demo");
 const refresh=useCallback(async()=>{const [available,linked]=await Promise.all([getQoinBrokerOAuthProviders(),getQoinBrokerOAuthConnections()]);setProviders(available.items);setConnections(linked.items);},[]);
 useEffect(()=>{const params=new URLSearchParams(window.location.search);if(params.get("broker_oauth")==="connected"){setNotice((params.get("broker_id")||"Broker")+" connected. Discover its accounts below.");window.history.replaceState({},document.title,window.location.pathname+window.location.hash);}else if(params.get("broker_oauth")==="error"){setError((params.get("broker_id")||"Broker")+" authorization was cancelled or declined.");window.history.replaceState({},document.title,window.location.pathname+window.location.hash);}void refresh().catch(e=>setError(e instanceof Error?e.message:"Broker authorization could not be loaded."));},[refresh]);
 async function connectIg(){setBusy("ig");setError("");try{const result=await connectIgSessionV3({identifier:igIdentifier,password:igPassword,api_key:igApiKey,environment:igEnvironment});setAccounts(current=>({...current,ig:result.items}));setIgPassword("");setIgApiKey("");setNotice("IG session-v3 connected. Discovered accounts remain pending verification and cannot trade yet.");await refresh();}catch(e){setIgPassword("");setIgApiKey("");setError(e instanceof Error?e.message:"IG session-v3 connection failed.");}finally{setBusy("");}}
 async function connect(id:string){setBusy(id);setError("");try{const result=await startQoinBrokerOAuth(id);window.location.assign(result.authorization_url);}catch(e){setError(e instanceof Error?e.message:"Broker authorization could not be started.");setBusy("");}}
 async function discover(id:string){setBusy(id);setError("");try{const result=await discoverQoinBrokerOAuthAccounts(id);setAccounts(current=>({...current,[id]:result.items}));}catch(e){setError(e instanceof Error?e.message:"Provider account discovery is not configured for this broker.");}finally{setBusy("");}}
 async function verifyAccount(account:DiscoveredAccount){
  const key=account.broker_id+":"+account.account_id;setBusy(key);setError("");
  try{
   const result=await verifyQoinBrokerAccount(account.broker_id,account.account_id);
   setAccounts(current=>({...current,[account.broker_id]:(current[account.broker_id]||[]).map(item=>item.account_id===account.account_id?{...item,account_verified:true,trading_enabled:result.trading_enabled,status:result.status}:item)}));
   setNotice(result.message);await onConnected?.();
  }catch(e){setError(e instanceof Error?e.message:"Provider account verification failed; the account remains unavailable for trading.");}
  finally{setBusy("");}
 }
 async function revoke(id:string){setBusy(id);setError("");try{const result=await revokeQoinBrokerOAuth(id);setNotice(result.provider_revocation==="revoked"?"Provider authorization revoked and local tokens cleared.":result.provider_revocation==="not_supported"?"Local tokens cleared; this provider does not expose a configured remote revocation endpoint.":result.provider_revocation==="revocation_failed"?"Local tokens cleared, but provider-side revocation failed. Revoke access in the broker portal as well.":"Broker disconnected.");await refresh();}catch(e){setError(e instanceof Error?e.message:"Broker authorization could not be revoked.");}finally{setBusy("");}}
 return <section className="qoin-broker-oauth" aria-label="Broker authorization">
  <div className="qoin-live-trading-heading"><strong>Broker authorization</strong><small>Connect through each broker's official authorization page. Your Qoin sign-in remains the account owner. cTrader authorization can expose eligible Pepperstone and IC Markets accounts linked to your cTrader ID.</small></div>
  {notice?<p role="status">{notice}</p>:null}
  {error?<p className="qoin-live-error" role="alert">{error}</p>:null}
  <div className="qoin-live-account-state" key="ig-session-v3">
   <strong>IG · Session v3</strong>
   <span>{connections.some(connection=>connection.broker_id==="ig")?"Authorized":"Not connected"}</span>
   {connections.some(connection=>connection.broker_id==="ig")?<><button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void discover("ig")}>Refresh IG accounts</button><button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void revoke("ig")}>Disconnect IG</button></>:null}
   <small>IG uses its official API-key and session-v3 login, not a Google OAuth redirect. Credentials are sent to the backend once; the password is not retained.</small>
   <form onSubmit={event=>{event.preventDefault();void connectIg();}}>
    <label>IG username<input autoComplete="username" value={igIdentifier} onChange={event=>setIgIdentifier(event.target.value)} required maxLength={30}/></label>
    <label>IG password<input type="password" autoComplete="current-password" value={igPassword} onChange={event=>setIgPassword(event.target.value)} required maxLength={350}/></label>
    <label>IG API key<input value={igApiKey} onChange={event=>setIgApiKey(event.target.value)} required maxLength={512}/></label>
    <label>Environment<select value={igEnvironment} onChange={event=>setIgEnvironment(event.target.value as "live"|"demo")}><option value="demo">Demo</option><option value="live">Live</option></select></label>
    <button type="submit" className="qoin-live-review-button" disabled={!!busy||!igIdentifier||!igPassword||!igApiKey}>{busy==="ig"?"Connecting…":"Connect IG"}</button>
   </form>
   {(accounts.ig||[]).map(account=><div key={account.account_id}><small>{account.name} · {account.account_id} · {account.account_verified?"provider verified": "verification required"}</small>{!account.account_verified?<button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void verifyAccount(account)}>{busy===account.broker_id+":"+account.account_id?"Verifying…":"Verify account"}</button>:null}</div>)}
  </div>
  {providers.length===0?<p>No authorization-code OAuth providers are configured on this deployment. IG session-v3 providers use their separate official connection methods.</p>:providers.map(id=>{const linked=connections.find(x=>x.broker_id===id);return <div className="qoin-live-account-state" key={id}><strong>{id==="ctrader"?"Pepperstone & IC Markets · cTrader":id.replace(/[_-]/g," ")}</strong><span>{linked?"Authorized":"Not connected"}</span>{linked?<><button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void discover(id)}>{busy===id?"Loading…":"Discover accounts"}</button><button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void revoke(id)}>{busy===id?"Revoking…":"Disconnect"}</button>{(accounts[id]||[]).map(account=><div key={account.account_id}><small>{account.name} · {account.account_id} · {account.account_verified?"provider verified":"verification required"}</small>{!account.account_verified?<button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void verifyAccount(account)}>{busy===account.broker_id+":"+account.account_id?"Verifying…":"Verify account"}</button>:null}</div>)}</>:<button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void connect(id)}>{busy===id?"Opening…":"Connect"}</button>}</div>;})}
 </section>;
}
