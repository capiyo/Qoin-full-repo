export type QoinUser = { uid: string; email: string; displayName: string; photoURL: string | null };
const TOKEN_KEY = "qoin:session:v1";
const API_BASE = (import.meta as ImportMeta & { env?: { VITE_QOIN_API_URL?: string } }).env?.VITE_QOIN_API_URL || "";
function endpoint(path: string) { return API_BASE.replace(/\/$/, "") + path; }
function saveToken(token: string | null) { if (typeof window === "undefined") return; if (token) window.localStorage.setItem(TOKEN_KEY, token); else window.localStorage.removeItem(TOKEN_KEY); }
export function getQoinSessionToken(): string { if (typeof window === "undefined") throw new Error("Sign in to continue."); const token=window.localStorage.getItem(TOKEN_KEY); if(!token) throw new Error("Sign in to continue."); return token; }
async function authRequest<T>(path:string, body:unknown):Promise<T>{const response=await fetch(endpoint(path),{method:"POST",headers:{"content-type":"application/json"},credentials:"include",body:JSON.stringify(body)});const data=await response.json().catch(()=>({}));if(!response.ok)throw new Error(typeof data.error==="string"?data.error:response.status===429?"Please wait before requesting another code.":response.status===503?"Email verification is not configured on the server yet.":"Could not complete sign-in. Check the details and try again.");return data as T;}
export async function requestQoinEmailCode(email:string):Promise<void>{await authRequest("/auth/request-code",{email});}
export async function verifyQoinEmailCode(email:string,code:string):Promise<QoinUser>{const result=await authRequest<{token:string;user:{id:string;email:string;display_name:string}}>("/auth/verify-code",{email,code});saveToken(result.token);const user={uid:result.user.id,email:result.user.email,displayName:result.user.display_name,photoURL:null};window.dispatchEvent(new CustomEvent("qoin:auth-change",{detail:user}));return user;}
export async function signOutQoinUser():Promise<void>{saveToken(null);window.dispatchEvent(new CustomEvent("qoin:auth-change",{detail:null}));}
export function subscribeQoinAuth(callback:(user:QoinUser|null)=>void){let active=true;const read=()=>{if(!active)return;const token=typeof window!=="undefined"?window.localStorage.getItem(TOKEN_KEY):null;if(!token){callback(null);return;}void fetch(endpoint("/auth/me"),{headers:{authorization:"Bearer "+token}}).then(async response=>{if(!response.ok)throw new Error("Session expired");const data=await response.json();if(active)callback({uid:data.user.id,email:data.user.email,displayName:data.user.display_name,photoURL:null});}).catch(()=>{saveToken(null);if(active)callback(null);});};const listener=()=>read();window.addEventListener("qoin:auth-change",listener);read();return()=>{active=false;window.removeEventListener("qoin:auth-change",listener);};}
export async function getQoinFirebaseIdToken():Promise<string>{return getQoinSessionToken();}
export async function uploadQoinAvatar(_file:Blob):Promise<string>{throw new Error("Profile image storage will be enabled after Qoin's account media endpoint is configured.");}
export async function getQoinArchivedSymbols():Promise<string[]>{return [];}
export async function saveQoinArchivedSymbols(_symbols:string[]):Promise<void>{}
export async function getQoinBrokerSelections():Promise<string[]>{return [];}
export async function saveQoinBrokerSelections(_selections:string[]):Promise<void>{}
