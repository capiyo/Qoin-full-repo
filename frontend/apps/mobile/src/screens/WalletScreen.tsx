import React, { useCallback, useEffect, useRef, useState } from "react";
import { ActivityIndicator, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { Text, TextInput } from "../components/Typography";
import { SafeAreaView } from "react-native-safe-area-context";
import { createQoinPaymentIdempotencyKey, depositQoinWallet, getQoinPaymentHistory, getQoinWalletBalance, subscribeQoinAuth, withdrawQoinWallet, type QoinPaymentTransaction, type QoinWalletBalance } from "@qoin/core";

type Props = { onAuthRequested: () => void; onBack?: () => void };
const money = (value:number) => new Intl.NumberFormat("en-KE",{maximumFractionDigits:0}).format(value);
export function WalletScreen({onAuthRequested,onBack}:Props) {
  const [signedIn,setSignedIn]=useState(false); const [mode,setMode]=useState<"deposit"|"withdraw">("deposit");
  const [amount,setAmount]=useState("500"); const [phone,setPhone]=useState("");
  const [balance,setBalance]=useState<QoinWalletBalance|null>(null); const [history,setHistory]=useState<QoinPaymentTransaction[]>([]);
  const [busy,setBusy]=useState(false); const [status,setStatus]=useState(""); const [error,setError]=useState(""); const requestKey=useRef<string|null>(null);
  const refresh=useCallback(async()=>{const [b,h]=await Promise.all([getQoinWalletBalance(),getQoinPaymentHistory()]);setBalance(b);setHistory(h.items);},[]);
  useEffect(()=>subscribeQoinAuth(user=>setSignedIn(!!user)),[]);
  useEffect(()=>{if(!signedIn)return;let active=true;const load=async()=>{try{const [b,h]=await Promise.all([getQoinWalletBalance(),getQoinPaymentHistory()]);if(active){setBalance(b);setHistory(h.items);}}catch(e){if(active)setError(e instanceof Error?e.message:"Wallet unavailable.");}};void load();const timer=setInterval(()=>void load(),6000);return()=>{active=false;clearInterval(timer);};},[signedIn]);
  async function submit(){const value=Number(amount);setError("");setStatus("");if(!Number.isSafeInteger(value)||value<10||value>150000){setError("Enter KES 10–150,000.");return;}setBusy(true);try{requestKey.current??=createQoinPaymentIdempotencyKey();const result=mode==="deposit"?await depositQoinWallet(value,phone,requestKey.current):await withdrawQoinWallet(value,phone,requestKey.current);requestKey.current=null;setStatus(result.message);await refresh();}catch(e){setError(e instanceof Error?e.message:"Payment could not be started.");}finally{setBusy(false);}}
  return <SafeAreaView style={s.screen}><ScrollView contentContainerStyle={s.content}>
    {onBack?<Pressable accessibilityRole="button" onPress={onBack} style={s.back}><Text style={s.link}>‹ Back to research</Text></Pressable>:null}
    <Text style={s.eyebrow}>YOUR FUNSPOT ACCOUNT</Text><Text style={s.title}>Wallet</Text><Text style={s.subtitle}>Deposit or withdraw with M-Pesa. This funds your Funspot wallet only, not your broker account.</Text>
    {!signedIn?<View style={s.card}><Text style={s.body}>Sign in to access your wallet.</Text><Pressable style={s.primary} onPress={onAuthRequested}><Text style={s.primaryText}>Sign in</Text></Pressable></View>:<>
      <View style={s.balance}><Text style={s.muted}>Available balance</Text><Text style={s.amount}>{balance?"KES "+money(balance.available_kes??balance.balance_kes):"—"}</Text>{balance?.reserved_kes?<Text style={s.hint}>Reserved for pending withdrawals · KES {money(balance.reserved_kes)}</Text>:null}{balance?.total_kes!==undefined?<Text style={s.hint}>Total wallet funds · KES {money(balance.total_kes)}</Text>:null}</View>
      <View style={s.card}><View style={s.switch}><Pressable style={[s.switchItem,mode==="deposit"&&s.selected]} onPress={()=>{requestKey.current=null;setMode("deposit");}}><Text style={s.switchText}>Deposit</Text></Pressable><Pressable style={[s.switchItem,mode==="withdraw"&&s.selected]} onPress={()=>{requestKey.current=null;setMode("withdraw");}}><Text style={s.switchText}>Withdraw</Text></Pressable></View>
        <Text style={s.label}>Amount (KES)</Text><TextInput value={amount} onChangeText={value=>{requestKey.current=null;setAmount(value);}} keyboardType="number-pad" style={s.input} placeholder="500" placeholderTextColor="#848E9C"/>
        <Text style={s.label}>M-Pesa phone number</Text><TextInput value={phone} onChangeText={value=>{requestKey.current=null;setPhone(value);}} keyboardType="phone-pad" style={s.input} placeholder="07XXXXXXXX" placeholderTextColor="#848E9C"/>
        <Text style={s.hint}>{mode==="deposit"?"An STK Push will be sent to your phone.":"Funds are reserved while Safaricom processes the payout."}</Text>
        <Pressable style={[s.primary,busy&&s.disabled]} disabled={busy} onPress={()=>void submit()}>{busy?<ActivityIndicator color="#181A20"/>:<Text style={s.primaryText}>{mode==="deposit"?"Pay with M-Pesa":"Withdraw to M-Pesa"}</Text>}</Pressable>
        {status?<Text style={s.success}>{status}</Text>:null}{error?<Text style={s.error}>{error}</Text>:null}
      </View>
      <View style={s.card}><View style={s.historyHead}><Text style={s.section}>Transactions</Text><Pressable onPress={()=>void refresh()}><Text style={s.link}>Refresh</Text></Pressable></View>
        {history.length?history.map(item=><View key={item.id} style={s.transaction}><View style={{flex:1}}><Text style={s.body}>{item.type==="deposit"?"M-Pesa deposit":"M-Pesa withdrawal"} · KES {money(item.amount_kes)}</Text><Text style={s.hint}>{item.phone_number} · {item.created_at?new Date(item.created_at).toLocaleDateString():""}</Text>{item.manual_reconciliation_required?<Text style={s.error}>Manual M-Pesa reconciliation required. Do not repeat this withdrawal.</Text>:item.status==="unknown"?<Text style={s.hint}>Payment outcome is being verified. Do not submit this payment again.</Text>:item.status==="processing"&&item.status_query_error?<Text style={s.hint}>{item.status_query_error}</Text>:null}{item.wallet_reversed?<Text style={s.success}>Provider reversal reconciled to wallet.</Text>:null}</View><Text style={s.status}>{item.status.toUpperCase()}</Text></View>):<Text style={s.hint}>No wallet transactions yet.</Text>}
      </View><Text style={s.hint}>Deposits are credited after Safaricom confirmation. Withdrawals remain reserved until provider confirmation.</Text>
    </>}
  </ScrollView></SafeAreaView>;
}
const s=StyleSheet.create({
 screen:{flex:1,backgroundColor:"#0B0E11"},content:{padding:18,paddingBottom:28,gap:14},
 back:{alignSelf:"flex-start",paddingVertical:5},eyebrow:{color:"#F0B90B",fontSize:10,fontWeight:"800",letterSpacing:1.2},title:{color:"#EAECEF",fontSize:26,fontWeight:"700"},subtitle:{color:"#848E9C",fontSize:12,marginTop:-8},
 balance:{backgroundColor:"transparent",borderRadius:0,padding:18,borderWidth:0,borderColor:"transparent"},muted:{color:"#848E9C",fontSize:12},amount:{color:"#EAECEF",fontSize:30,fontWeight:"700",marginTop:8},
 card:{backgroundColor:"transparent",borderRadius:0,padding:16,borderWidth:0,borderColor:"transparent",gap:12},switch:{flexDirection:"row",gap:8},switchItem:{paddingVertical:9,paddingHorizontal:18,borderRadius:22,borderWidth:1,borderColor:"#2B3139"},selected:{backgroundColor:"#1E2329",borderColor:"#F0B90B"},switchText:{color:"#F0B90B",fontWeight:"700"},
 label:{color:"#848E9C",fontSize:12,fontWeight:"600"},input:{backgroundColor:"#181A20",borderColor:"#2B3139",borderWidth:1,borderRadius:11,padding:12,color:"#EAECEF"},hint:{color:"#848E9C",fontSize:11,lineHeight:17},body:{color:"#EAECEF",fontSize:13},primary:{backgroundColor:"#F0B90B",padding:14,borderRadius:24,alignItems:"center"},primaryText:{color:"#181A20",fontWeight:"800"},disabled:{opacity:.5},success:{color:"#0ECB81",fontSize:12},error:{color:"#F6465D",fontSize:12},historyHead:{flexDirection:"row",alignItems:"center",justifyContent:"space-between"},section:{color:"#EAECEF",fontWeight:"700",fontSize:16},link:{color:"#F0B90B",fontSize:12},transaction:{flexDirection:"row",alignItems:"center",gap:10,paddingVertical:12,borderBottomWidth:0,borderBottomColor:"transparent"},status:{color:"#F0B90B",fontSize:9,fontWeight:"700"}
});