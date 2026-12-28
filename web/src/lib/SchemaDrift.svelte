<script lang="ts">
  import { onMount } from 'svelte';
  import { i18n } from './i18n.svelte';
  import { postJson } from './api';
  import type { InputSchema, ContractVersion, ContractHead, DriftResult } from './schemaDrift';
  let { schema, grid = [], oncontract, onheader, onsheet }: {
    schema: InputSchema; grid?: {row:number; cells:string[]}[];
    oncontract: (runtime:Record<string, unknown>|null)=>void;
    onheader?: (row:number)=>void; onsheet?: (sheet:string)=>void;
  } = $props();
  const t=i18n.t;
  let versions=$state<ContractHead[]>([]), selected=$state(''), name=$state('');
  let result=$state<DriftResult|null>(null), error=$state(''), busy=$state(false);
  let optional=$state<string[]>([]), allowExtra=$state(true), cast=$state(true), limitLength=$state(false);
  let revision=$state(0);
  let maxLengths=$state<Record<string,number>>({});
  let selection=0;
  async function choose(head?: Pick<ContractHead,'name'|'revision'>) {
    const token=++selection;
    selected=head?.name??'';name=selected||schema.source;revision=head?.revision??0;
    result=null;oncontract(null);error='';optional=[];maxLengths={};allowExtra=true;cast=true;limitLength=false;
    if(!head)return;
    busy=true;
    try {
      const response=await fetch(`/api/schema-contracts/${encodeURIComponent(head.name)}?revision=${head.revision}`);
      if(!response.ok)throw new Error(`HTTP ${response.status}`);
      const v:ContractVersion=await response.json();
      if(token!==selection)return;
      optional=v.contract.optional;allowExtra=v.contract.allow_extra;cast=v.contract.cast;maxLengths={...v.contract.max_length};
    }catch(e){if(token===selection)error=String(e);}finally{if(token===selection)busy=false;}
  }
  async function load() {
    const r=await fetch('/api/schema-contracts');
    if(!r.ok) throw new Error(`HTTP ${r.status}`);
    versions=await r.json();
  }
  onMount(()=>{load().then(()=>choose(versions.find(v=>v.source===schema.source))).catch(e=>error=String(e));});
  $effect(()=> { schema; grid; result=null; oncontract(null); });
  async function compare() {
    error=''; busy=true;result=null;oncontract(null);
    const current=schema, contractName=selected, version=revision;
    try {
      const answer=await postJson<DriftResult>(`/api/schema-contracts/${encodeURIComponent(selected)}/check`,{revision,current:schema,grid:grid.map(r=>({row:r.row,cells:r.cells}))});
      if(current===schema && contractName===selected && version===revision) {result=answer;oncontract(answer.runtime);}
    } catch(e) {error=String(e);} finally {busy=false;}
  }
  async function save() {
    error='';busy=true;
    try {
      const v=await postJson<ContractVersion>('/api/schema-contracts',{name,expected_revision: name===selected?revision:0,contract:{schema,optional:optional.filter(n=>schema.columns.some(c=>c.name===n)),allow_extra:allowExtra,cast,max_length:Object.fromEntries(Object.entries(maxLengths).filter(([n])=>schema.columns.some(c=>c.name===n)))}});
      await load();await choose(v);await compare();
    } catch(e) {error=String(e);} finally {busy=false;}
  }
</script>
<section class="schema" aria-label={t('sd.title')} aria-busy={busy}>
  <h2>{t('sd.title')}</h2><p class="muted">{t('sd.hint')}</p>
  <div class="controls">
    <label>{t('sd.baseline')}<select value={selected} onchange={e=>choose(versions.find(v=>v.name===e.currentTarget.value))}><option value="">{t('sd.new')}</option>{#each versions as v}<option value={v.name}>{v.name} · v{v.revision}</option>{/each}</select></label>
    <button class="btn" disabled={!selected||busy} onclick={compare}>{t('sd.compare')}</button>
  </div>
  <details><summary>{t('sd.saveTitle')}</summary>
    <label>{t('sd.name')}<input bind:value={name} maxlength="256" /></label>
    <label><input type="checkbox" bind:checked={allowExtra}/>{t('sd.extra')}</label>
    <label><input type="checkbox" bind:checked={cast}/>{t('sd.cast')}</label>
    <label><input type="checkbox" bind:checked={limitLength} onchange={()=>maxLengths=limitLength?Object.fromEntries(schema.columns.map(c=>[c.name,c.max_chars])):{}}/>{t('sd.limit')}</label>
    {#each Object.entries(maxLengths) as [column,max]}<label>{column} · {t('columns.maxlen')}<input type="number" min="0" max="1000000" value={max} oninput={e=>{const n=Number(e.currentTarget.value);if(Number.isSafeInteger(n)&&n>=0)maxLengths={...maxLengths,[column]:n};}}/><button class="btn" onclick={()=>{const next={...maxLengths};delete next[column];maxLengths=next;}} aria-label={`${t('sd.removeLimit')}: ${column}`}>×</button></label>{/each}
    <fieldset><legend>{t('sd.optional')}</legend>{#each schema.columns as c}<label><input type="checkbox" bind:group={optional} value={c.name}/>{c.name}</label>{/each}</fieldset>
    <button class="btn" disabled={!name.trim()||busy} onclick={save}>{t('sd.save')} {name===selected?`v${revision+1}`:'v1'}</button>
  </details>
  {#if error}<p role="alert">{error}</p>{/if}
  {#if result}
    <p role="status">{result.name} · v{result.revision} — {t(`sd.${result.drift.severity}`)}</p>
    {#if !result.drift.changes.length}<p>{t('sd.same')}</p>{:else}
      <div class="scroll"><table><thead><tr><th>{t('sd.change')}</th><th>{t('sd.column')}</th><th>{t('sd.before')}</th><th>{t('sd.after')}</th><th>{t('sd.candidate')}</th></tr></thead><tbody>
      {#each result.drift.changes as c}<tr><td>{t(`sd.${c.code}`)} ({t(`sd.${c.severity}`)})</td><td>{c.column??'—'}</td><td>{c.expected??'—'}</td><td>{c.actual??'—'}</td><td>{c.suggestions.join(', ')}</td></tr>{/each}
      </tbody></table></div>
    {/if}
    {#if onheader}{#each result.drift.header_candidates as row}<button class="btn" onclick={()=>onheader?.(row)}>{t('sd.headerCandidate',{row})}</button>{/each}{/if}
    {#if onsheet}{#each result.drift.sheet_candidates as sheet}<button class="btn" onclick={()=>onsheet?.(sheet)}>{t('sd.sheetCandidate',{sheet})}</button>{/each}{/if}
    <p class="muted">{t('sd.applied')}</p>
  {/if}
</section>
<style>
  .schema{border:1px solid var(--line,#ddd);padding:1rem;border-radius:8px;margin:1rem 0;min-width:0}h2{font-size:1rem;margin:0 0 .5rem}.muted{font-size:.85rem;opacity:.75}.controls{display:flex;gap:.5rem;align-items:end;flex-wrap:wrap}label{display:flex;gap:.5rem;align-items:center;margin:.5rem 0;min-width:0}select,input:not([type=checkbox]){max-width:100%;min-width:0}details{margin-top:.75rem}fieldset{max-height:12rem;overflow:auto}.scroll{overflow:auto}table{border-collapse:collapse;width:100%;font-size:.85rem}th,td{text-align:left;padding:.4rem;border-bottom:1px solid #ddd;white-space:nowrap}summary{cursor:pointer}button{margin:.25rem 0}p[role=alert]{color:#b22}
</style>
