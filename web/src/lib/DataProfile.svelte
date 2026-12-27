<script lang="ts">
  import ProfileDistribution from './ProfileDistribution.svelte';
  import type { ProfileReport,ProfileOptions } from './api';
  import { i18n } from './i18n.svelte';
  let { report,onresample }: { report: ProfileReport; onresample?:(options:ProfileOptions)=>void } = $props();
  let sampling=$state<'first'|'reservoir'>('first'),size=$state(200),seed=$state('42'),columnName=$state('');
  $effect(()=>{sampling=report.sampling;size=report.sample_limit;seed=report.seed;});
  const column=$derived(report.columns.find(c=>c.column===columnName)??report.columns[0]);
  const t = i18n.t;
</script>
<section class="profile" aria-label={t('profile.title')}>
  <h2>{t('profile.title')}</h2>
  <p>{t('profile.scope', { sample: i18n.number(report.sampled_rows), total: i18n.number(report.rows_seen) })}</p>
  {#if !report.complete}<p>{t('profile.sampled')}</p>{/if}
  <p>{t('profile.method')}: {t(`profile.${report.sampling}`)} · {t('profile.seed')}: {report.seed}</p>
  {#if report.memory_limited}<p role="status">{t('profile.memoryLimited')}</p>{/if}
  <p>{t('profile.duplicates', { count: i18n.number(report.duplicate_rows) })}</p>
  {#if onresample}<form onsubmit={e=>{e.preventDefault();onresample?.({profileSampling:sampling,profileSize:size,profileSeed:seed});}}>
    <label>{t('profile.method')}<select bind:value={sampling}><option value="first">{t('profile.first')}</option><option value="reservoir">{t('profile.reservoir')}</option></select></label>
    <label>{t('profile.sampleSize')}<input type="number" min="1" max="10000" required bind:value={size}/></label>
    <label>{t('profile.seed')}<input type="text" inputmode="numeric" pattern={'[0-9]{1,20}'} required bind:value={seed}/></label>
    <button class="btn" type="submit">{t('profile.analyze')}</button>
    <p>{t('profile.scanHint')}</p>
  </form>{/if}
  <div class="scroll"><table class="summary">
    <thead><tr><th>{t('profile.column')}</th><th>{t('profile.type')}</th><th>{t('profile.null')}</th><th>{t('profile.unique')}</th><th>{t('profile.anomalies')}</th><th>{t('profile.findings')}</th></tr></thead>
    <tbody>{#each report.columns as c (c.column)}<tr>
      <td>{c.column}</td><td>{i18n.has(`type.${c.inferred_type}`)?t(`type.${c.inferred_type}`):c.inferred_type}</td><td>{(c.null_rate * 100).toFixed(1)}%</td><td>{(c.unique_rate * 100).toFixed(1)}%</td><td>{c.anomalies}</td>
      <td>{#if c.primary_key_candidate}<span>{t('profile.key')}</span>{/if}{#each c.findings as finding (finding)}<span>{t(`profile.${finding}`)}</span>{/each}</td>
    </tr>{/each}</tbody>
  </table></div>
  {#if column}<details class="distributions"><summary>{t('profile.distributions')}</summary>
    <label>{t('profile.column')}<select value={column.column} onchange={e=>columnName=e.currentTarget.value}>{#each report.columns as c}<option value={c.column}>{c.column}</option>{/each}</select></label>
    <ProfileDistribution {column}/>
  </details>{/if}
</section>
<style>
  form{display:flex;flex-wrap:wrap;gap:.5rem;align-items:end;margin:1rem 0}form p{flex-basis:100%}label{display:flex;flex-direction:column;gap:.25rem;font-size:.8125rem;min-width:0}input{width:100px}select{max-width:100%}.distributions{margin-top:1rem}summary{cursor:pointer;font-size:.875rem}
  .profile { grid-column: 1 / -1; min-width: 0; padding: 16px; border: 1px solid var(--line); border-radius: var(--r-control); }
  h2 { font-size: 1rem; margin: 0 0 8px; } p { color: var(--muted); font-size: .8125rem; margin: 4px 0; }
  .scroll { overflow-x: auto; } table { width: 100%; min-width: 640px; border-collapse: collapse; font-size: .8125rem; }
  th, td { text-align: left; padding: 8px; border-bottom: 1px solid var(--line); } td span { display: block; } th { white-space: nowrap; } td:last-child { min-width: 160px; }
</style>
