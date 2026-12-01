export type QoinUser = { uid: string; email: string; displayName: string; photoURL: string | null };
type AuthStorage = { getItem(key:string):Promise<string|null>; setItem(key:string,value:string):Promise<void>; removeItem(key:string):Promise<void> };
const TOKEN_KEY = "qoin:session:v1";
const runtime = globalThis as typeof globalThis & { __QOIN_API_URL?: string; __QOIN_AUTH_STORAGE?: AuthStorage; process?: { env?: Record<string,string|undefined> } };
declare const process: { env?: { EXPO_PUBLIC_QOIN_API_URL?: string } };
const API_BASE = runtime.__QOIN_API_URL || (typeof process !== "undefined" ? process.env?.EXPO_PUBLIC_QOIN_API_URL : undefined) || "";
let sessionToken: string | null = null;
const listeners = new Set<(user:QoinUser|null)=>void>();
function endpoint(path:string){return API_BASE.replace(/\/$/,"")+"/api/v1"+path;}
function storage():AuthStorage|null { return runtime.__QOIN_AUTH_STORAGE || null; }
async function persistToken(token:string|null){
  sessionToken=token;
  if(typeof window!=="undefined"){if(token)window.localStorage.setItem(TOKEN_KEY,token);else window.localStorage.removeItem(TOKEN_KEY);return;}
  const native=storage();if(native){if(token)await native.setItem(TOKEN_KEY,token);else await native.removeItem(TOKEN_KEY);}
}
function notify(user:QoinUser|null){listeners.forEach(listener=>listener(user));if(typeof window!=="undefined")window.dispatchEvent(new CustomEvent("qoin:auth-change",{detail:user}));}
export function setQoinAuthStorage(value:AuthStorage){runtime.__QOIN_AUTH_STORAGE=value;}
export function getQoinSessionToken():string{if(sessionToken)return sessionToken;if(typeof window!=="undefined"){sessionToken=window.localStorage.getItem(TOKEN_KEY);if(sessionToken)return sessionToken;}throw new Error("Sign in to continue.");}
async function authRequest<T>(path:string,body:unknown):Promise<T>{
  const response=await fetch(endpoint(path),{method:"POST",headers:{"content-type":"application/json"},body:JSON.stringify(body)});
  const data=await response.json().catch(()=>({}));
  if(!response.ok)throw new Error(typeof data.error==="string"?data.error:response.status===429?"Please wait before requesting another code.":response.status===503?"Email verification is not configured on the server yet.":"Could not complete sign-in. Check the details and try again.");
  return data as T;
}
export async function requestQoinEmailCode(email:string):Promise<void>{await authRequest("/auth/request-code",{email});}
export async function verifyQoinEmailCode(email:string,code:string):Promise<QoinUser>{
  const result=await authRequest<{token:string;user:{id:string;email:string;display_name:string}}>("/auth/verify-code",{email,code});
  await persistToken(result.token);
  const user={uid:result.user.id,email:result.user.email,displayName:result.user.display_name,photoURL:null};
  notify(user);return user;
}
export async function signOutQoinUser():Promise<void>{await persistToken(null);notify(null);}
export function subscribeQoinAuth(callback:(user:QoinUser|null)=>void){
  listeners.add(callback);
  const read=async()=>{
    try{
      let token=sessionToken;
      if(!token&&typeof window!=="undefined")token=window.localStorage.getItem(TOKEN_KEY);
      if(!token&&storage())token=await storage()!.getItem(TOKEN_KEY);
      sessionToken=token;
      if(!token){callback(null);return;}
      const response=await fetch(endpoint("/auth/me"),{headers:{authorization:"Bearer "+token}});
      if(!response.ok)throw new Error("Session expired");
      const data=await response.json();
      callback({uid:data.user.id,email:data.user.email,displayName:data.user.display_name,photoURL:null});
    }catch{await persistToken(null);callback(null);}
  };
  void read();
  const onStorage=()=>{sessionToken=null;void read();};
  if(typeof window!=="undefined")window.addEventListener("storage",onStorage);
  return()=>{listeners.delete(callback);if(typeof window!=="undefined")window.removeEventListener("storage",onStorage);};
}
export async function uploadQoinAvatar(_file:Blob):Promise<string>{throw new Error("Profile image storage will be available after the Qoin account-media endpoint is added.");}
async function preferenceRequest<T>(method:"GET"|"PUT",body?:unknown):Promise<T>{
 const response=await fetch(endpoint("/me/preferences"),{method,headers:{authorization:"Bearer "+getQoinSessionToken(),"content-type":"application/json"},...(body===undefined?{}:{body:JSON.stringify(body)})});
 const data=await response.json().catch(()=>({}));if(!response.ok)throw new Error("Could not synchronize your Qoin preferences.");return data as T;
}
export async function getQoinArchivedSymbols():Promise<string[]>{const data=await preferenceRequest<{archived_symbols?:unknown[]}>("GET");return Array.isArray(data.archived_symbols)?data.archived_symbols.filter((x):x is string=>typeof x==="string"):[];}
export async function saveQoinArchivedSymbols(symbols:string[]):Promise<void>{await preferenceRequest("PUT",{archived_symbols:[...new Set(symbols)].slice(0,500)});}
export async function getQoinBrokerSelections():Promise<string[]>{const data=await preferenceRequest<{broker_selections?:unknown[]}>("GET");return Array.isArray(data.broker_selections)?data.broker_selections.filter((x):x is string=>typeof x==="string"):[];}
export async function saveQoinBrokerSelections(selections:string[]):Promise<void>{await preferenceRequest("PUT",{broker_selections:[...new Set(selections)].slice(0,20)});}
