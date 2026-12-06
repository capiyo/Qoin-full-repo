export type QoinUser = { uid: string; email: string; displayName: string; photoURL: string | null };
import { qoinQueryClient, qoinRequestKey, cachePolicyForPath, invalidateQoinCachesForMutation } from "@qoin/cache";
type AuthStorage = { getItem(key:string):Promise<string|null>; setItem(key:string,value:string):Promise<void>; removeItem(key:string):Promise<void> };
export type QoinFirebaseUser = { uid:string; email:string|null; displayName:string|null; photoURL:string|null };
export type QoinFirebaseAuthAdapter = {
  currentUser():QoinFirebaseUser|null;
  getIdToken():Promise<string|null>;
  onAuthStateChanged(callback:(user:QoinFirebaseUser|null)=>void):()=>void;
  signOut():Promise<void>;
};
const TOKEN_KEY = "qoin:session:v1";
const runtime = globalThis as typeof globalThis & { __QOIN_API_URL?: string; __QOIN_AUTH_STORAGE?: AuthStorage; process?: { env?: Record<string,string|undefined> } };
declare const process: { env: { EXPO_PUBLIC_QOIN_API_URL?: string } };
let sessionToken: string | null = null;
let emailSessionUser:QoinUser|null=null;
let activeAuthMethod:"firebase"|"email"|null=null;
let authRevision=0;
let firebaseAdapter:QoinFirebaseAuthAdapter|null=null;
const listeners = new Set<(user:QoinUser|null)=>void>();
function isBrowser(){return typeof document!=="undefined";}
function endpoint(path:string){const base=runtime.__QOIN_API_URL || (typeof process !== "undefined" ? process.env.EXPO_PUBLIC_QOIN_API_URL : undefined) || (isBrowser()?"":"http://127.0.0.1:8080");return base.replace(/\/$/,"")+"/api/v1"+path;}
function storage():AuthStorage|null { return runtime.__QOIN_AUTH_STORAGE || null; }
async function readStoredToken():Promise<string|null>{
  if(sessionToken)return sessionToken;
  if(isBrowser()){sessionToken=window.localStorage.getItem(TOKEN_KEY);return sessionToken;}
  sessionToken=await storage()?.getItem(TOKEN_KEY)??null;
  return sessionToken;
}
async function persistToken(token:string|null){
  sessionToken=token;
  if(isBrowser()){if(token)window.localStorage.setItem(TOKEN_KEY,token);else window.localStorage.removeItem(TOKEN_KEY);return;}
  const native=storage();if(native){if(token)await native.setItem(TOKEN_KEY,token);else await native.removeItem(TOKEN_KEY);}
}
function notify(user:QoinUser|null){authRevision++;listeners.forEach(listener=>listener(user));if(isBrowser())window.dispatchEvent(new CustomEvent("qoin:auth-change",{detail:user}));}
export function setQoinAuthStorage(value:AuthStorage){runtime.__QOIN_AUTH_STORAGE=value;}
export function setQoinFirebaseAuthAdapter(adapter:QoinFirebaseAuthAdapter){firebaseAdapter=adapter;}
export function getQoinAuthUserId():string|null{return emailSessionUser?.uid??firebaseAdapter?.currentUser()?.uid??null;}
export function getQoinSessionToken():string{if(sessionToken)return sessionToken;if(isBrowser()){sessionToken=window.localStorage.getItem(TOKEN_KEY);if(sessionToken)return sessionToken;}throw new Error("Sign in to continue.");}
export async function getQoinSessionTokenAsync():Promise<string>{
  if(activeAuthMethod==="firebase"&&firebaseAdapter){const token=await firebaseAdapter.getIdToken();if(token)return token;}
  if(activeAuthMethod!=="email"&&firebaseAdapter?.currentUser()){const token=await firebaseAdapter.getIdToken();if(token)return token;}
  const emailToken=await readStoredToken();
  if(emailToken)return emailToken;
  const firebaseToken=await firebaseAdapter?.getIdToken();
  if(firebaseToken)return firebaseToken;
  if(emailToken)return emailToken;
  throw new Error("Sign in to continue.");
}
async function authRequest<T>(path:string,body:unknown):Promise<T>{
  const response=await fetch(endpoint(path),{method:"POST",headers:{"content-type":"application/json"},body:JSON.stringify(body)});
  const data=await response.json().catch(()=>({}));
  if(!response.ok)throw new Error(typeof data.error==="string"?data.error:response.status===429?"Please wait before requesting another code.":response.status===503?"Email verification is not configured on the server yet.":response.status===400?"Enter a valid email address and verification code.":response.status===401?"That code is incorrect or has expired. Request a new one and try again.":"Could not complete sign-in. Check the details and try again.");
  return data as T;
}
export async function requestQoinEmailCode(email:string):Promise<void>{
  const normalized=email.trim().toLowerCase();
  if(!normalized||!/^\S+@\S+\.\S+$/.test(normalized))throw new Error("Enter a valid email address.");
  await authRequest("/auth/request-code",{email:normalized});
}
export async function verifyQoinEmailCode(email:string,code:string):Promise<QoinUser>{
  const normalized=email.trim().toLowerCase();
  if(!/^\S+@\S+\.\S+$/.test(normalized))throw new Error("Enter a valid email address.");
  if(!/^\d{6}$/.test(code.trim()))throw new Error("Enter the six-digit verification code.");
  const result=await authRequest<{token:string;user:{id:string;email:string;display_name:string}}>("/auth/verify-code",{email:normalized,code:code.trim()});
  if(firebaseAdapter?.currentUser())await firebaseAdapter.signOut();
  activeAuthMethod="email";
  emailSessionUser={uid:result.user.id,email:result.user.email,displayName:result.user.display_name,photoURL:null};
  await persistToken(result.token);
  notify(emailSessionUser);return emailSessionUser;
}
export async function signOutQoinUser():Promise<void>{
  const wasFirebase=activeAuthMethod==="firebase"||Boolean(firebaseAdapter?.currentUser());
  activeAuthMethod=null;emailSessionUser=null;
  if(wasFirebase)await firebaseAdapter?.signOut();
  await persistToken(null);notify(null);
}
async function readFirebaseUser(callback:(user:QoinUser|null)=>void,user:QoinFirebaseUser|null){
  const revision=authRevision;
  if(!user){activeAuthMethod=null;await readEmailSession(callback);return;}
  activeAuthMethod="firebase";
  emailSessionUser=null;
  await persistToken(null);
  try{
    const token=await firebaseAdapter?.getIdToken();
    if(!token){if(revision===authRevision)callback(null);return;}
    const response=await fetch(endpoint("/auth/me"),{headers:{authorization:"Bearer "+token}});
    if(!response.ok){if(revision===authRevision)callback(null);return;}
    const data=await response.json();
    if(revision!==authRevision)return;
    callback({uid:data.user.id,email:data.user.email||user.email||"",displayName:data.user.display_name||user.displayName||"Funspot user",photoURL:user.photoURL});
  }catch{if(revision===authRevision)callback(null);}
}
async function readEmailSession(callback:(user:QoinUser|null)=>void){
  const revision=authRevision;
  try{
    const token=await readStoredToken();
    if(revision!==authRevision)return;
    if(!token){emailSessionUser=null;callback(null);return;}
    const response=await fetch(endpoint("/auth/me"),{headers:{authorization:"Bearer "+token}});
    if(revision!==authRevision)return;
    if(response.status===401||response.status===403){await persistToken(null);emailSessionUser=null;if(revision===authRevision)callback(null);return;}
    if(!response.ok){callback(null);return;}
    const data=await response.json();
    if(revision!==authRevision)return;
    activeAuthMethod="email";
    emailSessionUser={uid:data.user.id,email:data.user.email||"",displayName:data.user.display_name||"Funspot user",photoURL:null};
    callback(emailSessionUser);
  }catch{if(revision===authRevision)callback(null);}
}
export function subscribeQoinAuth(callback:(user:QoinUser|null)=>void){
  listeners.add(callback);
  let generation=0;
  const publishEmail=()=>{const current=++generation;void readEmailSession(user=>{if(current===generation)callback(user);});};
  const unsubscribe=firebaseAdapter?.onAuthStateChanged(user=>{
    const current=++generation;
    if(user){void readFirebaseUser(value=>{if(current===generation)callback(value);},user);}
    else void readEmailSession(value=>{if(current===generation)callback(value);});
  });
  if(!firebaseAdapter)publishEmail();
  const onStorage=()=>{generation++;void readEmailSession(user=>callback(user));};
  if(isBrowser())window.addEventListener("storage",onStorage);
  return()=>{listeners.delete(callback);unsubscribe?.();if(isBrowser())window.removeEventListener("storage",onStorage);};
}
async function performPreferenceRequest<T>(method:"GET"|"PUT",body?:unknown):Promise<T>{
 const token=await getQoinSessionTokenAsync();
 const response=await fetch(endpoint("/me/preferences"),{method,headers:{authorization:"Bearer "+token,"content-type":"application/json"},...(body===undefined?{}:{body:JSON.stringify(body)})});
 const data=await response.json().catch(()=>({}));if(!response.ok)throw new Error("Could not synchronize your Qoin preferences.");
 if(method!=="GET")invalidateQoinCachesForMutation(qoinQueryClient,"/api/v1/me/preferences",method);
 return data as T;
}
async function preferenceRequest<T>(method:"GET"|"PUT",body?:unknown):Promise<T>{
 if(method!=="GET")return performPreferenceRequest<T>(method,body);
 const key=qoinRequestKey(getQoinAuthUserId()??"public","/api/v1/me/preferences");
 const policy=cachePolicyForPath("/api/v1/me/preferences");
 if(!key||!policy)return performPreferenceRequest<T>(method,body);
 return qoinQueryClient.fetchQuery({queryKey:key,queryFn:()=>performPreferenceRequest<T>(method,body),staleTime:policy.staleTime,gcTime:24*60*60*1000});
}
export async function getQoinArchivedSymbols():Promise<string[]>{const data=await preferenceRequest<{archived_symbols?:unknown[]}>("GET");return Array.isArray(data.archived_symbols)?data.archived_symbols.filter((x):x is string=>typeof x==="string"):[];}
export async function saveQoinArchivedSymbols(symbols:string[]):Promise<void>{await preferenceRequest("PUT",{archived_symbols:[...new Set(symbols)].slice(0,500)});}
export async function getQoinBrokerSelections():Promise<string[]>{const data=await preferenceRequest<{broker_selections?:unknown[]}>("GET");return Array.isArray(data.broker_selections)?data.broker_selections.filter((x):x is string=>typeof x==="string"):[];}
export async function saveQoinBrokerSelections(selections:string[]):Promise<void>{await preferenceRequest("PUT",{broker_selections:[...new Set(selections)].slice(0,20)});}
