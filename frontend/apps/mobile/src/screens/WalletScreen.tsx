import React, { useCallback, useEffect, useRef, useState } from "react";
import { ActivityIndicator, Pressable, ScrollView, StyleSheet, Text, TextInput, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { createQoinPaymentIdempotencyKey, depositQoinWallet, getQoinPaymentHistory, getQoinWalletBalance, subscribeQoinAuth, withdrawQoinWallet, type QoinPaymentTransaction, type QoinWalletBalance } from "@qoin/core";

type Props = { onAuthRequested: () => void };
const money = (value:number) => new Intl.NumberFormat("en-KE",{maximumFractionDigits:0}).format(value);
export function WalletScreen({onAuthRequested}:Props) {
  const [signedIn,setSignedIn]=useState(false); const [mode,setMode]=useState<"deposit"|"withdraw">("deposit");
  const [amount,setAmount]=useState("500"); const [phone,setPhone]=useState("");
  const [balance,setBalance]=useState<QoinWalletBalance|null>(null); const [history,setHistory]=useState<QoinPaymentTransaction[]>([]);
  const [busy,setBusy]=useState(false); const [status,setStatus]=useState(""); const [error,setError]=useState(""); const requestKey=useRef<string|null>(null);
  const refresh=useCallback(async()=>{const [b,h]=await Promise.all([getQoinWalletBalance(),getQoinPaymentHistory()]);setBalance(b);setHistory(h.items);},[]);
  useEffect(()=>subscribeQoinAuth(user=>setSignedIn(!!user)),[]);
  useEffect(()=>{if(!signedIn)return;let active=true;const load=async()=>{try{const [b,h]=await Promise.all([getQoinWalletBalance(),getQoinPaymentHistory()]);if(active){setBalance(b);setHistory(h.items);}}catch(e){if(active)setError(e instanceof Error?e.message:"Wallet unavailable.");}};void load();const timer=setInterval(()=>void load(),6000);return()=>{active=false;clearInterval(timer);};},[signedIn]);
  async function submit(){const value=Number(amount);setError("");setStatus("");if(!Number.isSafeInteger(value)||value<10||value>150000){setError("Enter KES 10–150,000.");return;}setBusy(true);try{requestKey.current??=createQoinPaymentIdempotencyKey();const result=mode==="deposit"?await depositQoinWallet(value,phone,requestKey.current):await withdrawQoinWallet(value,phone,requestKey.current);requestKey.current=null;setStatus(result.message);await refresh();}catch(e){setError(e instanceof Error?e.message:"Payment could not be started.");}finally{setBusy(false);}}
  return <SafeAreaView style={s.screen}><ScrollView contentContainerStyle={s.content}>
    <Text style={s.eyebrow}>YOUR QOIN ACCOUNT</Text><Text style={s.title}>Wallet</Text><Text style={s.subtitle}>Deposit or withdraw with M-Pesa.</Text>
    {!signedIn?<View style={s.card}><Text style={s.body}>Sign in to access your wallet.</Text><Pressable style={s.primary} onPress={onAuthRequested}><Text style={s.primaryText}>Sign in</Text></Pressable></View>:<>
      <View style={s.balance}><Text style={s.muted}>Available balance</Text><Text style={s.amount}>{balance?"KES "+money(balance.balance_kes):"—"}</Text></View>
      <View style={s.card}><View style={s.switch}><Pressable style={[s.switchItem,mode==="deposit"&&s.selected]} onPress={()=>{requestKey.current=null;setMode("deposit");}}><Text style={s.switchText}>Deposit</Text></Pressable><Pressable style={[s.switchItem,mode==="withdraw"&&s.selected]} onPress={()=>{requestKey.current=null;setMode("withdraw");}}><Text style={s.switchText}>Withdraw</Text></Pressable></View>
        <Text style={s.label}>Amount (KES)</Text><TextInput value={amount} onChangeText={value=>{requestKey.current=null;setAmount(value);}} keyboardType="number-pad" style={s.input} placeholder="500" placeholderTextColor="#7B8494"/>
        <Text style={s.label}>M-Pesa phone number</Text><TextInput value={phone} onChangeText={value=>{requestKey.current=null;setPhone(value);}} keyboardType="phone-pad" style={s.input} placeholder="07XXXXXXXX" placeholderTextColor="#7B8494"/>
        <Text style={s.hint}>{mode==="deposit"?"An STK Push will be sent to your phone.":"Funds are reserved while Safaricom processes the payout."}</Text>
        <Pressable style={[s.primary,busy&&s.disabled]} disabled={busy} onPress={()=>void submit()}>{busy?<ActivityIndicator color="#FFFFFF"/>:<Text style={s.primaryText}>{mode==="deposit"?"Pay with M-Pesa":"Withdraw to M-Pesa"}</Text>}</Pressable>
        {status?<Text style={s.success}>{status}</Text>:null}{error?<Text style={s.error}>{error}</Text>:null}
      </View>
      <View style={s.card}><View style={s.historyHead}><Text style={s.section}>Transactions</Text><Pressable onPress={()=>void refresh()}><Text style={s.link}>Refresh</Text></Pressable></View>
        {history.length?history.map(item=><View key={item.id} style={s.transaction}><View style={{flex:1}}><Text style={s.body}>{item.type==="deposit"?"M-Pesa deposit":"M-Pesa withdrawal"} · KES {money(item.amount_kes)}</Text><Text style={s.hint}>{item.phone_number} · {item.created_at?new Date(item.created_at).toLocaleDateString():""}</Text></View><Text style={s.status}>{item.status.toUpperCase()}</Text></View>):<Text style={s.hint}>No wallet transactions yet.</Text>}
      </View><Text style={s.hint}>Deposits are credited after Safaricom confirmation. Withdrawals remain reserved until provider confirmation.</Text>
    </>}
  </ScrollView></SafeAreaView>;
}
const s=StyleSheet.create({
 screen:{flex:1,backgroundColor:"#FFFFFF"},content:{padding:18,paddingBottom:120,gap:14},
 eyebrow:{color:"#2563EB",fontSize:10,fontWeight:"800",letterSpacing:1.2},title:{color:"#1D4ED8",fontSize:26,fontWeight:"700"},subtitle:{color:"#7B8494",fontSize:12,marginTop:-8},
 balance:{backgroundColor:"#FFFFFF",borderRadius:18,padding:18,borderWidth:1,borderColor:"#DCE4EF"},muted:{color:"#7B8494",fontSize:12},amount:{color:"#1D4ED8",fontSize:30,fontWeight:"700",marginTop:8},
 card:{backgroundColor:"#FFFFFF",borderRadius:18,padding:16,borderWidth:1,borderColor:"#DCE4EF",gap:12},switch:{flexDirection:"row",gap:8},switchItem:{paddingVertical:9,paddingHorizontal:18,borderRadius:22,borderWidth:1,borderColor:"#DCE4EF"},selected:{backgroundColor:"#F4F6FA",borderColor:"#2563EB"},switchText:{color:"#2563EB",fontWeight:"700"},
 label:{color:"#7B8494",fontSize:12,fontWeight:"600"},input:{backgroundColor:"#FFFFFF",borderColor:"#DCE4EF",borderWidth:1,borderRadius:11,padding:12,color:"#1D4ED8"},hint:{color:"#7B8494",fontSize:11,lineHeight:17},body:{color:"#1D4ED8",fontSize:13},primary:{backgroundColor:"#2563EB",padding:14,borderRadius:24,alignItems:"center"},primaryText:{color:"#FFFFFF",fontWeight:"800"},disabled:{opacity:.5},success:{color:"#2563EB",fontSize:12},error:{color:"#7B8494",fontSize:12},historyHead:{flexDirection:"row",alignItems:"center",justifyContent:"space-between"},section:{color:"#1D4ED8",fontWeight:"700",fontSize:16},link:{color:"#2563EB",fontSize:12},transaction:{flexDirection:"row",alignItems:"center",gap:10,paddingVertical:12,borderBottomWidth:1,borderBottomColor:"#DCE4EF"},status:{color:"#2563EB",fontSize:9,fontWeight:"700"}
});