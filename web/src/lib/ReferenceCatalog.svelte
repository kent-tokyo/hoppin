<script lang="ts">
  import {onMount} from 'svelte';
  import {i18n} from './i18n.svelte';
  import {referenceQuery,referenceRequest,type ReferenceVersion,type ReferenceHead} from './referenceData';
  import {emptyPipeline,freeName} from './pipeline';
  import {inlineToml} from './schemaDrift';
  const t=i18n.t;
  let versions=$state<ReferenceHead[]>([]),selected=$state<ReferenceVersion|null>(null),sample=$state<(string|null)[][]>([]),truncated=$state(false);
  let name=$state(''),version=$state(''),note=$state(''),file=$state<File|null>(null),error=$state(''),busy=$state(false);
  let encoding=$state(''),delimiter=$state(''),sheet=$state(''),header=$state('auto'),filter=$state('');
  let token=0;
  async function load(){versions=await referenceRequest<ReferenceHead[]>(`/api/reference-data?${new URLSearchParams(filter?{reference:filter}:{})}`);}
  onMount(()=>{load().catch(e=>error=String(e));});
  async function choose(v:ReferenceHead){const id=++token;selected=null;sample=[];error='';busy=true;try{const p=await referenceRequest<{version:ReferenceVersion;sample:(string|null)[][];truncated:boolean}>(`/api/reference-data/preview?${referenceQuery(v)}`);if(id===token){selected=p.version;sample=p.sample;truncated=p.truncated;}}catch(e){if(id===token)error=String(e);}finally{if(id===token)busy=false;}}
  async function save(){if(!file)return;busy=true;error='';const q=new URLSearchParams({reference:name,version,name:file.name,note,header});if(encoding)q.set('encoding',encoding);if(delimiter)q.set('delimiter',delimiter);if(sheet)q.set('sheet',sheet);try{const v=await referenceRequest<ReferenceVersion>(`/api/reference-data/import?${q}`,{method:'POST',body:file});filter='';await load();await choose(v);}catch(e){error=String(e);}finally{busy=false;}}
  function use(v:ReferenceVersion){try{const saved=JSON.parse(localStorage.getItem('hoppin.pipeline')??'null');if(saved?.steps?.length&&!confirm(t('pe.newConfirm')))return;}catch{/* Replace a damaged local draft. */}const p=emptyPipeline();const name=freeName(p,t('st.reference-input'));const fields=Object.entries({file:v.file,reference:v.reference,version:v.version,sha256:v.sha256,columns:v.columns}).map(([key,value])=>({key,value:inlineToml(value)}));p.steps=[{name,type:'reference-input',fields}];p.layout={[name]:[48,48]};localStorage.setItem('hoppin.pipeline',JSON.stringify(p));location.hash='#pipeline';}
  async function find(){busy=true;error='';try{await load();}catch(e){error=String(e);}finally{busy=false;}}
</script>
<section class="catalog" aria-label={t('ref.title')} aria-busy={busy}>
<h1>{t('ref.title')}</h1><p class="muted">{t('ref.hint')}</p>
<details><summary>{t('ref.import')}</summary><div class="form">
<label>{t('ref.name')}<input bind:value={name} maxlength="256"/></label><label>{t('ref.version')}<input bind:value={version} maxlength="128"/></label>
<label>{t('ref.note')}<input bind:value={note} maxlength="4096"/></label>
<label>{t('ref.file')}<input type="file" accept=".csv,.tsv,.xlsx,.xls,.xlsb,.ods,.hoppin-ref" onchange={e=>file=e.currentTarget.files?.[0]??null}/></label>
<p class="muted small">{t('ref.types')}</p>
<label>{t('ref.encoding')}<input bind:value={encoding} placeholder="UTF-8"/></label><label>{t('ref.delimiter')}<input bind:value={delimiter} placeholder=","/></label>
<label>{t('ref.sheet')}<input bind:value={sheet}/></label><label>{t('ref.header')}<input bind:value={header} placeholder="auto"/></label>
<button class="btn primary" disabled={busy||!file||!name.trim()||!version.trim()} onclick={save}>{t('ref.save')}</button>
</div></details>
<div class="filters"><label>{t('ref.find')}<input bind:value={filter}/></label><button class="btn" disabled={busy} onclick={find}>{t('ref.refresh')}</button></div>
{#if error}<p role="alert">{error}</p>{/if}
<p class="muted small">{t('ref.limit')}</p>
<div class="scroll"><table><thead><tr><th>{t('ref.name')}</th><th>{t('ref.version')}</th><th>{t('ref.rows')}</th><th>{t('ref.author')}</th><th>SHA-256</th></tr></thead><tbody>{#each versions as v (JSON.stringify([v.reference,v.version]))}<tr><td><button class="link" onclick={()=>choose(v)} disabled={busy}>{v.reference}</button></td><td>{v.version}</td><td>{i18n.number(v.rows)}</td><td>{v.created_by}</td><td class="mono">{v.sha256.slice(0,12)}</td></tr>{/each}</tbody></table></div>
<details><summary>{t('ref.exact')}</summary><button class="btn" disabled={busy||!name||!version} onclick={async()=>{try{const v=await referenceRequest<ReferenceVersion>(`/api/reference-data/version?${referenceQuery({reference:name,version})}`);await choose(v);}catch(e){error=String(e);}}}>{t('ref.open')}</button></details>
{#if selected}
<h2>{selected.reference} · {selected.version}</h2><p class="mono digest">SHA-256: {selected.sha256}</p><p>{selected.note}</p>
<div class="actions"><button class="btn primary" disabled={busy} onclick={()=>selected&&use(selected)}>{t('ref.use')}</button><a class="btn" href={`/api/reference-data/download?${referenceQuery(selected)}`} download="reference.hoppin-ref">{t('ref.download')}</a></div>
<p class="muted small">{t('ref.preview')}{truncated?` · ${t('ref.truncated')}`:''}</p>
<div class="scroll"><table><thead><tr>{#each selected.columns as c}<th>{c.name}<small>{c.type}</small></th>{/each}</tr></thead><tbody>{#each sample as row}<tr>{#each row as value}<td class:null={value===null}>{value??'NULL'}</td>{/each}</tr>{/each}</tbody></table></div>
{/if}
</section>
<style>
.catalog{width:100%;max-width:1100px;margin:1.5rem auto;min-width:0}h1{font-size:1.4rem}h2{font-size:1.1rem;overflow-wrap:anywhere}.muted{opacity:.75}.small,small{font-size:.85rem}.form{display:grid;grid-template-columns:minmax(0,1fr);gap:.5rem;max-width:36rem;padding:1rem 0}label{display:flex;gap:.5rem;align-items:center;flex-wrap:wrap;min-width:0}input{max-width:100%;min-width:0}input:not([type=file]){flex:1}.filters,.actions{display:flex;gap:.5rem;align-items:center;flex-wrap:wrap;margin:1rem 0}.scroll{overflow:auto;max-width:100%}table{border-collapse:collapse;width:100%;font-size:.9rem}th,td{padding:.5rem;text-align:left;white-space:pre-wrap;border-bottom:1px solid var(--line,#ddd);max-width:24rem;overflow-wrap:anywhere;min-width:7rem}small{display:block;opacity:.6}.mono{font-family:monospace}.digest{overflow-wrap:anywhere;font-size:.85rem}.null{opacity:.5}button.link{background:transparent;border:0;padding:0;color:inherit;text-decoration:underline;text-underline-offset:.2em;cursor:pointer;text-align:left;font:inherit}summary{cursor:pointer;margin:.7rem 0}p[role=alert]{color:#b22;overflow-wrap:anywhere}
</style>
