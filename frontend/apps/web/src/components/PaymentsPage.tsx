import { useCallback, useEffect, useRef, useState } from "react";
import { createQoinPaymentIdempotencyKey, depositQoinWallet, getQoinPaymentHistory, getQoinWalletBalance, withdrawQoinWallet, type QoinPaymentTransaction, type QoinWalletBalance } from "@qoin/core";
import "./PaymentsPage.css";
type Props = { onBack: () => void; initialMode?: "deposit" | "withdraw" };
const money = (amount: number) => new Intl.NumberFormat("en-KE", { maximumFractionDigits: 0 }).format(amount);
export default function PaymentsPage({ onBack, initialMode = "deposit" }: Props) {
  const [mode,setMode]=useState<"deposit"|"withdraw">(initialMode);
  const requestKey=useRef<string|null>(null);
  const [amount,setAmount]=useState("500"); const [phone,setPhone]=useState("");
  const [balance,setBalance]=useState<QoinWalletBalance|null>(null);
  const [history,setHistory]=useState<QoinPaymentTransaction[]>([]);
  const [busy,setBusy]=useState(false); const [message,setMessage]=useState(""); const [error,setError]=useState("");
  const refresh=useCallback(async()=>{const [b,h]=await Promise.all([getQoinWalletBalance(),getQoinPaymentHistory()]);setBalance(b);setHistory(h.items);},[]);
  useEffect(()=>{let active=true;const load=async()=>{try{const [b,h]=await Promise.all([getQoinWalletBalance(),getQoinPaymentHistory()]);if(active){setBalance(b);setHistory(h.items);}}catch(e){if(active)setError(e instanceof Error?e.message:"Wallet could not be loaded.");}};void load();const timer=window.setInterval(()=>void load(),6000);return()=>{active=false;window.clearInterval(timer);};},[]);
  async function submit(event:React.FormEvent<HTMLFormElement>){event.preventDefault();setBusy(true);setError("");setMessage("");const value=Number(amount);if(!Number.isSafeInteger(value)||value<10||value>150000){setError("Enter an amount between KES 10 and KES 150,000.");setBusy(false);return;}try{requestKey.current??=createQoinPaymentIdempotencyKey();const result=mode==="deposit"?await depositQoinWallet(value,phone,requestKey.current):await withdrawQoinWallet(value,phone,requestKey.current);requestKey.current=null;setMessage(result.message);await refresh();}catch(e){setError(e instanceof Error?e.message:"The payment could not be started.");try{await refresh();}catch{/* keep original error */}}finally{setBusy(false);}}
  return <main className="qoin-account-page qoin-payments-page">
    <div className="account-page-heading"><div><p className="eyebrow">YOUR QOIN ACCOUNT</p><h1>Wallet</h1><p>Deposit to your Qoin wallet or withdraw an available balance to M-Pesa.</p></div><button className="secondary-button" onClick={onBack}>Back to research</button></div>
    <section className="account-page-card qoin-wallet-balance"><div><span>Available balance</span><strong>{balance?"KES "+money(balance.available_kes??balance.balance_kes):"—"}</strong></div><small>Wallet currency · Kenyan shillings</small>{balance?.reserved_kes? <small>Reserved for pending withdrawals · KES {money(balance.reserved_kes)}</small>:null}{balance?.total_kes!==undefined?<small>Total wallet funds · KES {money(balance.total_kes)}</small>:null}</section>
    <section className="account-page-card">
      <div className="qoin-payment-switch" role="tablist" aria-label="Wallet action"><button type="button" role="tab" aria-selected={mode==="deposit"} className={mode==="deposit"?"active":""} onClick={()=>{requestKey.current=null;setMode("deposit");setMessage("");setError("");}}>Deposit</button><button type="button" role="tab" aria-selected={mode==="withdraw"} className={mode==="withdraw"?"active":""} onClick={()=>{requestKey.current=null;setMode("withdraw");setMessage("");setError("");}}>Withdraw</button></div>
      <form className="qoin-payment-form" onSubmit={submit}>
        <label>Amount (KES)<input inputMode="numeric" type="number" min="10" max="150000" step="1" value={amount} onChange={e=>{requestKey.current=null;setAmount(e.target.value);}} required/></label>
        <label>M-Pesa phone number<input type="tel" autoComplete="tel" placeholder="07XXXXXXXX or 2547XXXXXXXX" value={phone} onChange={e=>{requestKey.current=null;setPhone(e.target.value);}} required/></label>
        <p>{mode==="deposit"?"You will receive an STK Push on your phone. Enter your M-Pesa PIN to approve it. A successful deposit confirms this number for withdrawals.":"Withdrawals can only go to the M-Pesa number confirmed by a successful deposit on this account. The requested amount is reserved while Safaricom processes the payout."}</p>
        <button className="primary-button" type="submit" disabled={busy}>{busy?"Submitting…":mode==="deposit"?"Pay with M-Pesa":"Withdraw to M-Pesa"}</button>
      </form>
      {message&&<p className="qoin-payment-message" role="status">{message}</p>}{error&&<p className="qoin-payment-error" role="alert">{error}</p>}
    </section>
    <section className="account-page-card"><div className="qoin-payment-history-heading"><div><p className="eyebrow">WALLET ACTIVITY</p><h2>Transactions</h2></div><button className="secondary-button" onClick={()=>void refresh().catch(e=>setError(e instanceof Error?e.message:"Refresh failed."))}>Refresh</button></div>
      <div className="qoin-payment-history">{history.length?history.map(item=><article key={item.id}><div><strong>{(item.type==="deposit"?"M-Pesa deposit":"M-Pesa withdrawal")+" · KES "+money(item.amount_kes)}</strong><small>{item.phone_number} · {item.created_at?new Date(item.created_at).toLocaleString():"Date unavailable"}</small>{item.receipt_number?<small>Receipt {item.receipt_number}</small>:null}{item.manual_reconciliation_required?<small className="qoin-payment-error">Manual M-Pesa reconciliation required. Do not repeat this withdrawal.</small>:item.status==="unknown"?<small>Payment outcome is being verified. Do not submit this payment again.</small>:item.status==="processing"&&item.status_query_error?<small>{item.status_query_error}</small>:null}{item.wallet_reversed?<small>Provider reversal reconciled to wallet.</small>:null}</div><span className={"qoin-payment-status "+item.status}>{item.status}</span></article>):<p className="account-page-status">No wallet transactions yet.</p>}</div>
    </section><p className="account-page-status">Deposits are credited only after Safaricom confirmation. Withdrawals remain reserved until Safaricom confirms success or failure.</p>
  </main>;
}