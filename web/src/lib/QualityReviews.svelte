<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import { i18n } from './i18n.svelte';
  let { me }: { me: string | null } = $props();
  const t = i18n.t;
  type Rule = {name:string;metric:string;value:string;min:string|null;max:string|null};
  type Review = {run_id:number;name:string;started_by:string|null;parameters:string[];status:string;reason:string|null;decided_by:string|null;resumed_run:number|null;requests:{proof:{step:string;digest:string};rows:number;rules:Rule[]}[]};
  let reviews = $state<Review[]>([]), reason = $state<Record<number,string>>({}), busy = $state(false), error = $state('');
  let parameters = $state<Record<number,Record<string,string>>>({});
  let destroyed = false, timer: ReturnType<typeof setTimeout> | undefined;
  async function call(path:string, body?:unknown) {
    const response = await fetch(path, body === undefined ? {} : {method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body)});
    if (!response.ok) throw new Error(await response.text());
    return response.json();
  }
  async function load() {
    try { reviews = await call('/api/quality-reviews'); for (const review of reviews) { parameters[review.run_id] ??= Object.fromEntries(review.parameters.map(n => [n,''])); } error = ''; } catch(e) { error = String(e); }
  }
  async function decide(id:number, decision:'approve'|'reject') {
    busy=true;error='';
    try { await call(`/api/quality-reviews/${id}`,{decision,reason:reason[id] ?? '',secrets:decision === 'approve' ? Object.entries(parameters[id] ?? {}).filter(([,value])=>value!=='') : []});parameters[id] = Object.fromEntries(Object.keys(parameters[id] ?? {}).map(n => [n,''])); await load(); }
    catch(e){error=String(e);}finally{busy=false;}
  }
  async function poll() {await load();if(!destroyed) timer=setTimeout(poll,3000);}
  onMount(() => void poll());onDestroy(()=>{destroyed=true;clearTimeout(timer);});
</script>
<section class="quality" aria-label={t('quality.title')}>
  <h2>{t('quality.title')}</h2><p class="muted">{t('quality.explain')}</p>
  {#if error}<p role="alert" class="bad">{error}</p>{/if}
  {#if !reviews.length}<p>{t('quality.empty')}</p>{/if}
  {#each reviews as review (review.run_id)}
    <article aria-label="{review.name} #{review.run_id}">
      <h3>{review.name} #{review.run_id}</h3>
      <p>{t('quality.status')}: {t(`quality.${review.status}`)}</p>
      {#each review.requests as request (request.proof.step)}
        <h4>{request.proof.step} · {i18n.number(request.rows)} {t('quality.rows')}</h4>
        <div class="scroll"><table><thead><tr><th>{t('quality.rule')}</th><th>{t('quality.metric')}</th><th>{t('quality.observed')}</th><th>{t('quality.min')}</th><th>{t('quality.max')}</th></tr></thead>
          <tbody>{#each request.rules as rule (rule.name)}<tr><td>{rule.name}</td><td>{rule.metric}</td><td>{rule.value}</td><td>{rule.min ?? '—'}</td><td>{rule.max ?? '—'}</td></tr>{/each}</tbody>
        </table></div>
      {/each}
      {#if review.reason}<p>{review.decided_by}: {review.reason}</p>{/if}
      {#if review.resumed_run}<p>{t('quality.resumed', {id:review.resumed_run})}</p>{/if}
      {#if review.status === 'pending'}
        {#if me && me === review.started_by}<p>{t('quality.another')}</p>{:else}
          {#if review.parameters.length}<p class="muted">{t('quality.parametersHint')}</p>{/if}
          {#each review.parameters as name (name)}<label>{t('quality.parameter', {name})}<input class="input" type="password" autocomplete="off" bind:value={parameters[review.run_id][name]} /></label>{/each}
          <label>{t('quality.reason')}<textarea class="input" rows="2" maxlength="4096" bind:value={reason[review.run_id]}></textarea></label>
          <div class="buttons"><button class="btn primary" disabled={busy || !reason[review.run_id]?.trim()} onclick={()=>void decide(review.run_id,'approve')}>{t('quality.approve')}</button>
          <button class="btn" disabled={busy || !reason[review.run_id]?.trim()} onclick={()=>void decide(review.run_id,'reject')}>{t('quality.reject')}</button></div>
        {/if}
      {/if}
    </article>
  {/each}
</section>
<style>
  .quality { display:grid; gap:12px; min-width:0; margin-top:24px; } h2,h3,h4,p {margin:0;} h2 {font-size:1.125rem;} h3,h4 {font-size:.875rem;}
  article {display:grid;gap:10px;border:1px solid var(--line);border-radius:var(--r-card);padding:16px;min-width:0;}
  .muted {color:var(--muted);} .bad {color:var(--negative);overflow-wrap:anywhere;}
  label {display:grid;gap:6px;} textarea {width:100%;min-height:60px;} .buttons {display:flex;gap:8px;flex-wrap:wrap;}
  .scroll {overflow:auto;} table {width:100%;min-width:460px;border-collapse:collapse;font-size:.8125rem;} th,td {text-align:left;padding:8px;border-bottom:1px solid var(--line);}
</style>
