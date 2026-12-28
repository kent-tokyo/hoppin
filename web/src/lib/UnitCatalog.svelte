<script lang="ts">
  import {onMount} from 'svelte';import {i18n} from './i18n.svelte';import {plainString,tomlString} from './pipeline';
  interface Unit {symbol:string;dimension:string;numerator:string;denominator:string;shift:string}
  let {from,to,onapply}:{from:string;to:string;onapply:(fields:Record<string,string>)=>void}=$props();const t=i18n.t;
  let units=$state<Unit[]>([]),error=$state(''),source=$state(''),target=$state('');
  $effect(()=>{source=plainString(from)??'';target=plainString(to)??'';});
  const dimension=$derived(units.find(u=>u.symbol===source)?.dimension);
  const targets=$derived(units.filter(u=>!dimension||u.dimension===dimension));
  onMount(()=>{fetch('/api/unit-catalog').then(async r=>{if(!r.ok)throw new Error(`HTTP ${r.status}`);units=await r.json();}).catch(e=>error=String(e));});
  function apply(){onapply({from:tomlString(source),to:tomlString(target),factor:'',offset:''});}
</script>
<details class="catalog"><summary>{t('units.catalog')}</summary><p>{t('units.hint')}</p>
{#if error}<p role="alert">{error}</p>{/if}
<label>{t('units.source')}<select value={source} onchange={e=>{source=e.currentTarget.value;target='';}}><option value="">—</option>{#each units as u}<option value={u.symbol}>{u.symbol} · {t(`units.${u.dimension}`)}</option>{/each}</select></label>
<label>{t('units.target')}<select bind:value={target}><option value="">—</option>{#each targets as u}<option value={u.symbol}>{u.symbol} · {t(`units.${u.dimension}`)}</option>{/each}</select></label>
<button type="button" class="btn" disabled={!dimension||!source||!target||!targets.some(u=>u.symbol===target)} onclick={apply}>{t('units.apply')}</button>
{#if dimension}<p class="small">{t('units.definition')}</p><div class="scroll"><table><thead><tr><th>{t('units.symbol')}</th><th>{t('units.ratio')}</th><th>{t('units.shift')}</th></tr></thead><tbody>{#each targets as u}<tr><td>{u.symbol}</td><td>{u.numerator} / {u.denominator}</td><td>{u.shift}</td></tr>{/each}</tbody></table></div>{/if}
</details>
<style>.catalog{margin:.75rem 0;border:1px solid var(--line,#ddd);border-radius:8px;padding:.6rem;min-width:0}.catalog summary{cursor:pointer}.catalog p{font-size:.85rem;opacity:.8}.catalog label{display:grid;gap:.3rem;margin:.6rem 0}.catalog select{min-width:0;max-width:100%}.scroll{overflow:auto;max-width:100%}table{border-collapse:collapse;font-size:.8rem}th,td{padding:.3rem;text-align:left;border-bottom:1px solid var(--line,#ddd);overflow-wrap:anywhere}p[role=alert]{color:#b22}</style>
