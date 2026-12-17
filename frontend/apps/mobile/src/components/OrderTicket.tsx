import React, { useEffect, useMemo, useState } from "react";
import { ActivityIndicator, Alert, Modal, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { Text, TextInput } from "./Typography";
import {
  getQoinBrokerAccounts, getQoinBrokerReadiness, getQoinForexRoutePreview, getQoinBrokerQuote, getQoinAlgorithmDecision, submitQoinOrder, reconcileQoinOrder,
  type QoinBrokerAccount, type QoinBrokerOrderReceipt, type QoinBrokerReadiness, type QoinForexRoutePreview, type QoinVectorDecision,
} from "@qoin/core";

type Props = { symbol: string; quote?: unknown };

function newClientOrderId() {
  return "qoin-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2);
}
function statePacedSymbolFor(symbol: string): string {
  return symbol.trim().toUpperCase().split(":").pop()?.replace(/_EXNESS$/, "") ?? "";
}
function forexPairFor(symbol: string): string | null {
  const leaf = symbol.trim().toUpperCase().split(":").pop()?.replace(/_EXNESS$/, "") ?? "";
  const pair = leaf.replace(/[\/_]/g, "");
  return /^[A-Z]{6}$/.test(pair) && pair.slice(0, 3) !== pair.slice(3) ? pair : null;
}

export function OrderTicket({ symbol }: Props) {
  const [open,setOpen]=useState(false);
  const [accounts,setAccounts]=useState<QoinBrokerAccount[]>([]);
  const [accountKey,setAccountKey]=useState("");
  const [readiness,setReadiness]=useState<QoinBrokerReadiness|null>(null);
  const [liveDecision,setLiveDecision]=useState<QoinVectorDecision|null>(null);
  const [quoteReady,setQuoteReady]=useState(false);
  const [quoteStatus,setQuoteStatus]=useState("");
  const [decisionLoading,setDecisionLoading]=useState(false);
  const [quantity,setQuantity]=useState("0.01");
  const [stop,setStop]=useState("");
  const [review,setReview]=useState(false);
  const [busy,setBusy]=useState(false);
  const [loading,setLoading]=useState(false);
  const [error,setError]=useState("");
  const [receipt,setReceipt]=useState<QoinBrokerOrderReceipt|null>(null);
  const [lastClientOrderId,setLastClientOrderId]=useState("");
  const [reconciledReceipt,setReconciledReceipt]=useState<QoinBrokerOrderReceipt["broker_receipt"]|null>(null);
  const [reconcileBusy,setReconcileBusy]=useState(false);
  const [routePreview,setRoutePreview]=useState<QoinForexRoutePreview|null>(null);
  const [routeLoading,setRouteLoading]=useState(false);
  const fxPair=forexPairFor(symbol);
  const orderInstrumentId=fxPair ? "FX:"+fxPair : symbol;

  useEffect(()=>{
    if(!open)return;
    let active=true;setAccounts([]);setAccountKey("");setLoading(true);
    getQoinBrokerAccounts().then(result=>{
      if(!active)return;
      setAccounts(result.items);
      const live=result.items.find(item=>item.account_type==="live"&&item.status==="active"&&item.trading_enabled);
      if(live&&!fxPair)setAccountKey(live.broker_id+":"+live.account_id);
    }).catch(reason=>{if(active)setError(reason instanceof Error?reason.message:"Broker accounts could not be loaded.");})
      .finally(()=>{if(active)setLoading(false);});
    return()=>{active=false;};
  },[open,fxPair]);

  useEffect(()=>{
    if(!open||!fxPair){setRoutePreview(null);setRouteLoading(false);return;}
    let active=true;setRouteLoading(true);setRoutePreview(null);
    getQoinForexRoutePreview(fxPair).then(result=>{
      if(!active)return;
      setRoutePreview(result);
      if(result.best_route)setAccountKey(current=>current||result.best_route!.broker_id+":"+result.best_route!.account_id);
    }).catch(reason=>{
      if(active)setError(reason instanceof Error?reason.message:"Fresh FX broker quotes could not be loaded.");
    }).finally(()=>{if(active)setRouteLoading(false);});
    return()=>{active=false;};
  },[open,fxPair]);

  const selected=useMemo(()=>accounts.find(item=>item.broker_id+":"+item.account_id===accountKey)??null,[accounts,accountKey]);
  const selectedCapabilities = readiness?.account_capabilities?.find(item =>
    item.broker_id === selected?.broker_id
    && item.account_id === selected?.account_id
    && item.instrument_id === orderInstrumentId
  )?.capabilities ?? null;
  const selectedSnapshot = readiness?.account_snapshots?.find(item =>
    item.broker_id === selected?.broker_id && item.account_id === selected?.account_id
  ) ?? null;

  useEffect(()=>{
    if(!open||!selected){
      setQuoteReady(false);setLiveDecision(null);setDecisionLoading(false);setQuoteStatus("");
      return;
    }
    let active=true,inFlight=false;
    const refresh=async()=>{
      if(inFlight)return;
      inFlight=true;setDecisionLoading(true);
      try{
        const quote=await getQoinBrokerQuote(selected.broker_id,selected.account_id,orderInstrumentId);
        if(!quote.quote_ready||!quote.quote||quote.state_paced_ingested!==true){
          throw new Error("Selected broker has no fresh quote admitted to the state-paced engine.");
        }
        if(active){
          setQuoteReady(true);
          setQuoteStatus("Fresh "+selected.broker_id.toUpperCase()+" quote · "+quote.quote.bid+" / "+quote.quote.ask+" · state-paced feed connected");
        }
        const decision=await getQoinAlgorithmDecision(statePacedSymbolFor(symbol),selected.broker_id);
        if(active)setLiveDecision(decision);
      }catch(reason){
        if(active){
          setQuoteReady(false);setLiveDecision(null);
          setQuoteStatus(reason instanceof Error?reason.message:"Live quote or authoritative decision is unavailable.");
        }
      }finally{
        inFlight=false;
        if(active)setDecisionLoading(false);
      }
    };
    void refresh();
    const interval=setInterval(()=>{void refresh();},5000);
    return()=>{active=false;clearInterval(interval);};
  },[open,selected?.broker_id,selected?.account_id,symbol,orderInstrumentId]);
  useEffect(()=>{
    if(!open||!selected){setReadiness(null);return;}
    let active=true;setReadiness(null);
    getQoinBrokerReadiness([selected.broker_id],selected.account_id,orderInstrumentId).then(result=>{if(active)setReadiness(result);})
      .catch(reason=>{if(active)setError(reason instanceof Error?reason.message:"Live account readiness could not be checked.");});
    return()=>{active=false;};
  },[open,selected?.broker_id,selected?.account_id,orderInstrumentId]);

  const qty=Number(quantity),protectiveStop=Number(stop);
  const side=liveDecision?.decision==="SELL"?"sell":"buy";
  const canReview=!!selected&&selected.account_type==="live"&&selected.status==="active"
    &&selected.trading_enabled&&!!readiness?.can_submit&&readiness.dispatch_enabled
    &&quoteReady&&!decisionLoading&&!!liveDecision?.decision_id
    &&liveDecision.state_paced_authoritative===true&&liveDecision.decision_authority==="state_paced_live"
    &&(liveDecision.decision==="BUY"||liveDecision.decision==="SELL")
    &&selectedCapabilities?.market_orders===true&&selectedCapabilities?.native_protective_orders===true
    &&!!readiness?.items.some(item=>item.id===selected.broker_id&&item.execution_ready)
    &&(!fxPair||(!routeLoading&&!!routePreview?.routes.some(route=>route.broker_id===selected.broker_id&&route.account_id===selected.account_id)))
    &&Number.isFinite(qty)&&qty>0&&Number.isFinite(protectiveStop)&&protectiveStop>0&&!busy;

  async function commit(){
    if(!selected||!canReview)return;
    setBusy(true);setError("");setReceipt(null);setReconciledReceipt(null);
    const orderId=newClientOrderId();setLastClientOrderId(orderId);
    try{
      const result=await submitQoinOrder({
        broker_id:selected.broker_id,
        decision_id:liveDecision!.decision_id!,
        order:{client_order_id:orderId,account_id:selected.account_id,instrument_id:orderInstrumentId,
          side,order_type:"market",quantity:quantity.trim(),limit_price:null,stop_price:null,
          time_in_force:"GTC",reduce_only:false},
        preflight:{protective_stop_price:stop.trim()},
      });
      setReceipt(result);setReview(false);
    }catch(reason){setError(reason instanceof Error?reason.message:"The broker did not accept the order.");}
    finally{setBusy(false);}
  }

  async function reconcile(){
    if(!lastClientOrderId||reconcileBusy)return;
    setReconcileBusy(true);setError("");
    try{setReconciledReceipt(await reconcileQoinOrder(lastClientOrderId));}
    catch(reason){setError(reason instanceof Error?reason.message:"The broker order could not be reconciled.");}
    finally{setReconcileBusy(false);}
  }

  return <>
    <Pressable style={styles.trigger} onPress={()=>{setOpen(true);setError("");}} accessibilityRole="button">
      <Text style={styles.triggerText}>Go live</Text>
    </Pressable>
    <Modal visible={open} transparent animationType="slide" onRequestClose={()=>setOpen(false)}>
      <View style={styles.overlay}>
        <ScrollView style={styles.sheet} contentContainerStyle={styles.content}>
          <View style={styles.header}><View><Text style={styles.eyebrow}>REAL-MONEY EXECUTION</Text><Text style={styles.title}>Live trading · {symbol}</Text></View>
            <Pressable onPress={()=>setOpen(false)} style={styles.close}><Text style={styles.closeText}>×</Text></Pressable>
          </View>
          <Text style={styles.note}>Orders go to your mapped broker account, not the Qoin M-Pesa wallet.</Text>
          {loading?<ActivityIndicator color="#F0B90B"/>:accounts.length===0?<Text style={styles.note}>No eligible live account is connected. Secure Exness credential entry is currently available in the web app's Live Trading panel; native-app credential entry is not available yet.</Text>:<>
            <Text style={styles.label}>Select broker account</Text>
            {accounts.map(account=>{
              const key=account.broker_id+":"+account.account_id,active=key===accountKey;
              return <Pressable key={key} onPress={()=>{setAccountKey(key);setReview(false);setReceipt(null);}}
                style={[styles.account,active&&styles.accountActive]}>
                <View style={{flex:1}}><Text style={styles.accountName}>{account.account_name}</Text><Text style={styles.accountMeta}>{account.broker_id.toUpperCase()} · {account.account_type.toUpperCase()} · {account.base_currency}</Text></View>
                <Text style={styles.accountPermission}>{account.trading_enabled?"ENABLED":"LOCKED"}</Text>
              </Pressable>;
            })}
            {fxPair?<View style={styles.readiness}>
              <Text style={styles.readinessTitle}>Forex quote routing · {fxPair}</Text>
              {routeLoading?<Text style={styles.note}>Comparing fresh quotes across your connected FX accounts…</Text>
                :routePreview?.best_route?<><Text style={styles.note}>Best quoted route: {routePreview.best_route.broker_id.toUpperCase()} · spread {routePreview.best_route.spread_bps} bps · quote age {routePreview.best_route.quote_age_ms} ms</Text>
                  {routePreview.routes.map(route=><Text key={route.broker_id+":"+route.account_id} style={styles.blocker}>{route.broker_id.toUpperCase()} · {route.bid}/{route.ask} · {route.spread_bps} bps</Text>)}</>
                :<Text style={styles.note}>No connected broker currently has a valid fresh quote for this pair. Live FX submission is disabled until a route is available.</Text>}
            </View>:null}
            <View style={styles.readiness}>
              <Text style={styles.readinessTitle}>Authoritative state-paced signal</Text>
              <Text style={styles.note}>{decisionLoading?"Loading the latest seven-force decision…":liveDecision?.decision==="BUY"||liveDecision?.decision==="SELL"?liveDecision.decision+" · "+(liveDecision.model_version??"state-paced vector engine"):(liveDecision?.decision??"WAIT")+" · No executable BUY/SELL signal."}</Text>
              <Text style={styles.blocker}>{quoteStatus}</Text>
            </View>
            <Text style={styles.label}>Quantity</Text><TextInput value={quantity} onChangeText={value=>{setQuantity(value);setReview(false);}} keyboardType="decimal-pad" style={styles.input}/>
            <Text style={styles.label}>Protective stop price</Text><TextInput value={stop} onChangeText={value=>{setStop(value);setReview(false);}} keyboardType="decimal-pad" style={styles.input} placeholder="Required for a new position" placeholderTextColor="#848E9C"/>
            {readiness?<View style={styles.readiness}><Text style={styles.readinessTitle}>{readiness.can_submit&&selectedCapabilities?.market_orders===true&&selectedCapabilities?.native_protective_orders===true?"Live account ready":"Live execution blocked"}</Text>{readiness.blockers.map(item=><Text key={item} style={styles.blocker}>{item}</Text>)}<Text style={styles.blocker}>{selectedCapabilities ? "Provider market orders: "+(selectedCapabilities.market_orders?"yes":"no")+" · native protection: "+(selectedCapabilities.native_protective_orders?"yes":"no")+" · account snapshot: "+(selectedCapabilities.account_snapshots?"yes":"no")+" · wallet funding: "+(selectedCapabilities.wallet_to_broker_funding?"yes":"no") : "Provider capabilities for this account/instrument are unavailable; live submission remains disabled."}</Text>
              <Text style={styles.blocker}>{selectedSnapshot ? "Verified broker account · Balance "+(selectedSnapshot.balance??"not reported")+" "+selectedSnapshot.account_currency+" · Equity "+selectedSnapshot.equity+" · Available margin "+selectedSnapshot.available_margin+" · Gross exposure "+selectedSnapshot.gross_exposure : "Verified broker account balance/equity snapshot is unavailable."}</Text></View>:<Text style={styles.note}>Checking broker account and operator release gates…</Text>}
            {review?<View style={styles.review}><Text style={styles.readinessTitle}>Review before sending</Text><Text style={styles.note}>{side.toUpperCase()} {quantity} {symbol} · Market order · {liveDecision?.decision_id}</Text><Text style={styles.note}>Attached protective stop: {stop}</Text>
              <Text style={styles.note}>This sends a real-money order. Server-side quote, margin, instrument and risk checks run before dispatch.</Text>
              <Pressable disabled={!canReview||busy} style={[styles.primary,(!canReview||busy)&&styles.disabled]} onPress={()=>Alert.alert("Confirm real-money order",side.toUpperCase()+" "+quantity+" "+symbol+" will be sent to "+(selected?.account_name??"the selected account")+".",[ {text:"Cancel",style:"cancel"},{text:"Confirm & submit",style:"destructive",onPress:()=>void commit()} ])}>
                {busy?<ActivityIndicator color="#0B0E11"/>:<Text style={styles.primaryText}>Confirm & submit live order</Text>}
              </Pressable>
            </View>:<Pressable disabled={!canReview} style={[styles.primary,!canReview&&styles.disabled]} onPress={()=>setReview(true)}><Text style={styles.primaryText}>Review live order</Text></Pressable>}
          </>}
          {error?<Text style={styles.error}>{error}</Text>:null}
          {error.toLowerCase().includes("reconcil")&&lastClientOrderId?<Pressable style={styles.secondary} disabled={selectedCapabilities?.order_reconciliation!==true||reconcileBusy} onPress={()=>void reconcile()}><Text style={styles.sideText}>{reconcileBusy?"Checking broker…":"Reconcile existing order"}</Text></Pressable>:null}
          {receipt?<View style={styles.receipt}><Text style={styles.readinessTitle}>Broker acknowledgement received</Text><Text style={styles.note}>{receipt.broker_receipt.status} · {receipt.broker_receipt.broker_order_id}</Text><Text style={styles.note}>Risk-checked notional: {receipt.risk.notional_account_currency} · Maximum loss at stop: {receipt.risk.maximum_loss_account_currency}</Text></View>:null}
          {reconciledReceipt?<View style={styles.receipt}><Text style={styles.readinessTitle}>Broker order reconciled</Text><Text style={styles.note}>{reconciledReceipt.status} · {reconciledReceipt.broker_order_id}</Text></View>:null}
        </ScrollView>
      </View>
    </Modal>
  </>;
}

const styles=StyleSheet.create({
 trigger:{position:"absolute",right:16,bottom:204,paddingVertical:10,paddingHorizontal:17,borderRadius:22,backgroundColor:"#1E2329",borderWidth:1,borderColor: "#2B3139",elevation:8},
 triggerText:{color: "#F0B90B",fontSize:10,fontWeight:"900"},
 overlay:{flex:1,justifyContent:"flex-end",backgroundColor:"rgba(100,116,139,0.16)"},
 sheet:{maxHeight:"88%",borderTopLeftRadius:20,borderTopRightRadius:20,overflow:"hidden",backgroundColor:"#0B0E11",borderWidth:0,borderColor:"transparent"},
 content:{padding:17,paddingBottom:35,gap:10},
 header:{flexDirection:"row",alignItems:"center",justifyContent:"space-between",gap:12},
 eyebrow:{color: "#F0B90B",fontSize:9,fontWeight:"900",letterSpacing:1.2},title:{color: "#EAECEF",fontSize:18,fontWeight:"800",marginTop:4},
 close:{width:34,height:34,borderRadius:17,alignItems:"center",justifyContent:"center",backgroundColor: "#181A20"},closeText:{color: "#EAECEF",fontSize:22},
 note:{color:"#B7BDC6",fontSize:10,lineHeight:16},label:{color:"#B7BDC6",fontSize:10,fontWeight:"800",marginTop:4},
 account:{flexDirection:"row",alignItems:"center",gap:8,padding:11,borderRadius:10,borderWidth:1,borderColor: "#2B3139",backgroundColor: "#0B0E11"},
 accountActive:{borderColor:"#F0B90B",backgroundColor:"#1E2329"},accountName:{color: "#EAECEF",fontSize:11,fontWeight:"800"},accountMeta:{color: "#848E9C",fontSize:8,marginTop:3},accountPermission:{color: "#848E9C",fontSize:8,fontWeight:"900"},
 sideRow:{flexDirection:"row",gap:8,marginTop:4},side:{flex:1,padding:11,alignItems:"center",borderRadius:9,backgroundColor: "#0B0E11",borderWidth:1,borderColor: "#2B3139"},sideActive:{backgroundColor:"#1E2329",borderColor:"#F0B90B"},sideText:{color: "#F0B90B",fontWeight:"900",fontSize:10},
 input:{padding:11,borderRadius:9,borderWidth:1,borderColor: "#2B3139",backgroundColor: "#0B0E11",color: "#EAECEF",fontSize:12},
 readiness:{gap:5,padding:11,borderRadius:0,backgroundColor:"transparent"},readinessTitle:{color: "#F0B90B",fontSize:10,fontWeight:"900"},blocker:{color:"#B7BDC6",fontSize:9,lineHeight:14},
 review:{gap:8,padding:12,borderRadius:0,borderWidth:0,borderColor:"transparent",backgroundColor:"transparent"},secondary:{alignItems:"center",padding:11,borderRadius:20,borderWidth:1,borderColor: "#2B3139",backgroundColor:"#1E2329"},
 primary:{alignItems:"center",padding:13,borderRadius:22,backgroundColor: "#F0B90B"},primaryText:{color:"#0B0E11",fontSize:10,fontWeight:"900"},disabled:{opacity:.35},
 error:{color: "#848E9C",fontSize:10},receipt:{gap:6,padding:11,borderRadius:0,backgroundColor:"transparent"}
});
