export type ReferenceHead=Pick<ReferenceVersion,"reference"|"version"|"sha256"|"created_at"|"rows"|"created_by">;
export interface ReferenceVersion {reference:string;version:string;sha256:string;bytes:number;rows:number;columns:{name:string;type:string}[];created_at:number;created_by:string;source:string;note:string;file:string}
export interface ReferenceUse {scope:string[];pipeline:string;step:string;reference:string;version:string;sha256:string;bytes:number;rows:number;complete:boolean;verified:boolean;columns:[string,string][]}
export const referenceQuery=(v:Pick<ReferenceVersion,'reference'|'version'>)=>new URLSearchParams({reference:v.reference,version:v.version}).toString();
export async function referenceRequest<T>(url:string,init?:RequestInit):Promise<T>{const r=await fetch(url,init);if(!r.ok){const body=await r.text();try{throw new Error(JSON.parse(body).error??body);}catch(e){if(e instanceof SyntaxError)throw new Error(body||`HTTP ${r.status}`);throw e;}}return r.json();}
