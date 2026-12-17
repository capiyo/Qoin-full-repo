import { useCallback, useEffect, useState } from "react";
import { getQoinBrokerOAuthConnections, getQoinBrokerOAuthProviders, revokeQoinBrokerOAuth, startQoinBrokerOAuth } from "@qoin/core";
type Connection = { broker_id: string; status: string; expires_at_ms: number };
export default function BrokerOAuthConnect() {
 const [providers,setProviders]=useState<string[]>([]); const [connections,setConnections]=useState<Connection[]>([]);
 const [busy,setBusy]=useState(""); const [error,setError]=useState("");
 const refresh=useCallback(async()=>{const [available,linked]=await Promise.all([getQoinBrokerOAuthProviders(),getQoinBrokerOAuthConnections()]);setProviders(available.items);setConnections(linked.items);},[]);
 useEffect(()=>{void refresh().catch(e=>setError(e instanceof Error?e.message:"Broker authorization could not be loaded."));},[refresh]);
 async function connect(id:string){setBusy(id);setError("");try{const result=await startQoinBrokerOAuth(id);window.location.assign(result.authorization_url);}catch(e){setError(e instanceof Error?e.message:"Broker authorization could not be started.");setBusy("");}}
 async function revoke(id:string){setBusy(id);setError("");try{await revokeQoinBrokerOAuth(id);await refresh();}catch(e){setError(e instanceof Error?e.message:"Broker authorization could not be revoked.");}finally{setBusy("");}}
 return <section className="qoin-broker-oauth" aria-label="Broker authorization">
  <div className="qoin-live-trading-heading"><strong>Broker authorization</strong><small>Connect through each broker's official authorization page. Your Funspot sign-in remains the account owner.</small></div>
  {error?<p className="qoin-live-error" role="alert">{error}</p>:null}
  {providers.length===0?<p>No official OAuth providers are configured on this deployment. Brokers requiring API credentials or MT5 use their separate supported connection method.</p>:providers.map(id=>{const linked=connections.find(x=>x.broker_id===id);return <div className="qoin-live-account-state" key={id}><strong>{id.replace(/[_-]/g," ")}</strong><span>{linked?"Authorized":"Not connected"}</span>{linked?<button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void revoke(id)}>{busy===id?"Revoking…":"Disconnect"}</button>:<button type="button" className="qoin-live-review-button" disabled={!!busy} onClick={()=>void connect(id)}>{busy===id?"Opening…":"Connect"}</button>}</div>;})}
 </section>;
}
