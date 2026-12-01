import React, { useState } from "react";
import { View, Text as NativeText, TextInput, type TextProps, Pressable, StyleSheet, ActivityIndicator } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import type { NativeStackScreenProps } from "@react-navigation/native-stack";
import { requestQoinEmailCode, verifyQoinEmailCode } from "@qoin/core";
import { colors } from "../theme";
import type { RootStackParamList } from "../../App";

function Text(props:TextProps){const flattened=StyleSheet.flatten(props.style);const weight=flattened?.fontWeight;const fontFamily=flattened?.fontFamily??(weight==="700"||weight==="800"||weight==="900"||weight==="bold"?"DMSans_700Bold":weight==="500"||weight==="600"?"DMSans_500Medium":"DMSans_400Regular");return <NativeText {...props} style={[{fontFamily},props.style]}/>;}
type Props=NativeStackScreenProps<RootStackParamList,"Login">;
export function LoginScreen({navigation}:Props){
  const [email,setEmail]=useState("");const [code,setCode]=useState("");const [codeSent,setCodeSent]=useState(false);const [busy,setBusy]=useState(false);const [error,setError]=useState("");
  const sendCode=async()=>{setError("");setBusy(true);try{await requestQoinEmailCode(email);setCodeSent(true);}catch(cause){setError(cause instanceof Error?cause.message:"Could not send your verification code.");}finally{setBusy(false);}};
  const verify=async()=>{setError("");setBusy(true);try{await verifyQoinEmailCode(email,code);navigation.goBack();}catch(cause){setError(cause instanceof Error?cause.message:"That code could not be verified.");}finally{setBusy(false);}};
  return <SafeAreaView style={styles.screen}><View style={styles.card}>
    <View style={styles.mark}><Text style={styles.markText}>q</Text></View>
    <Text style={styles.kicker}>PRIVATE QOIN WORKSPACE</Text><Text style={styles.brand}>Continue to Qoin</Text>
    <Text style={styles.subtitle}>Sign in when you choose to save research or access private account features. Public market research remains available without an account.</Text>
    {!codeSent?<><Text style={styles.label}>Email address</Text><TextInput style={styles.input} value={email} onChangeText={setEmail} placeholder="you@example.com" placeholderTextColor="#718579" keyboardType="email-address" autoCapitalize="none" autoComplete="email" editable={!busy}/><Pressable style={[styles.button,(busy||!email.trim())&&styles.disabled]} disabled={busy||!email.trim()} onPress={()=>void sendCode()}>{busy?<ActivityIndicator color="#102016"/>:<Text style={styles.buttonText}>Continue with email</Text>}</Pressable></>:<><Text style={styles.label}>6-digit verification code</Text><TextInput style={styles.input} value={code} onChangeText={value=>setCode(value.replace(/\\D/g,"").slice(0,6))} placeholder="000000" placeholderTextColor="#718579" keyboardType="number-pad" autoComplete="one-time-code" maxLength={6} editable={!busy}/><Pressable style={[styles.button,(busy||code.length!==6)&&styles.disabled]} disabled={busy||code.length!==6} onPress={()=>void verify()}>{busy?<ActivityIndicator color="#102016"/>:<Text style={styles.buttonText}>Verify email and continue</Text>}</Pressable><Pressable style={styles.cancel} disabled={busy} onPress={()=>{setCodeSent(false);setCode("");}}><Text style={styles.cancelText}>Use a different email</Text></Pressable></>}
    {error?<Text style={styles.error}>{error}</Text>:null}
    <Pressable style={styles.cancel} disabled={busy} onPress={()=>navigation.goBack()}><Text style={styles.cancelText}>Not now</Text></Pressable>
    <Text style={styles.footnote}>Qoin sends a one-time code to your email. No password, Google sign-in, or Firebase account required.</Text>
  </View></SafeAreaView>;
}
const styles=StyleSheet.create({
 screen:{flex:1,backgroundColor:colors.bgPrimary,justifyContent:"center",padding:20},
 card:{backgroundColor:colors.bgSecondary,borderColor:colors.border,borderWidth:1,borderRadius:22,padding:24},
 mark:{width:42,height:42,borderRadius:14,backgroundColor:"#1B3827",alignItems:"center",justifyContent:"center",marginBottom:18},
 markText:{color:colors.accent,fontSize:24,fontWeight:"800"},
 kicker:{color:colors.accent,fontSize:9,fontWeight:"800",letterSpacing:2,marginBottom:9},
 brand:{color:colors.textPrimary,fontSize:27,fontWeight:"800"},
 subtitle:{color:colors.textMuted,fontSize:12,lineHeight:19,marginTop:9,marginBottom:20},
 label:{color:colors.textMuted,fontSize:11,fontWeight:"700",marginTop:8,marginBottom:7},
 input:{backgroundColor:"#0E1612",borderColor:"#244B33",borderWidth:1,borderRadius:12,color:colors.textPrimary,paddingHorizontal:14,paddingVertical:14,fontSize:15},
 button:{backgroundColor:colors.accent,borderRadius:13,padding:15,alignItems:"center",marginTop:14},
 disabled:{opacity:0.5},
 buttonText:{color:"#102016",fontWeight:"800",fontSize:13},
 cancel:{alignItems:"center",padding:14,marginTop:5},
 cancelText:{color:colors.textMuted,fontSize:12,fontWeight:"700"},
 footnote:{color:colors.textMuted,fontSize:10,textAlign:"center",lineHeight:16,marginTop:9},
 error:{color:"#E0A4A4",fontSize:11,lineHeight:16,marginTop:10},
});
