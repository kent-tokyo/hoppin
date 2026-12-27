<script lang="ts">
  import type { ProfileReport } from './api';
  import { i18n } from './i18n.svelte';
  let { report }: { report: ProfileReport } = $props();
  const t = i18n.t;
</script>
<section class="profile" aria-label={t('profile.title')}>
  <h2>{t('profile.title')}</h2>
  <p>{t('profile.scope', { sample: i18n.number(report.sampled_rows), total: i18n.number(report.rows_seen) })}</p>
  {#if !report.complete}<p>{t('profile.sampled')}</p>{/if}
  <p>{t('profile.duplicates', { count: i18n.number(report.duplicate_rows) })}</p>
  <div class="scroll"><table>
    <thead><tr><th>{t('profile.column')}</th><th>{t('profile.type')}</th><th>{t('profile.null')}</th><th>{t('profile.unique')}</th><th>{t('profile.anomalies')}</th><th>{t('profile.findings')}</th></tr></thead>
    <tbody>{#each report.columns as c (c.column)}<tr>
      <td>{c.column}</td><td>{c.inferred_type}</td><td>{(c.null_rate * 100).toFixed(1)}%</td><td>{(c.unique_rate * 100).toFixed(1)}%</td><td>{c.anomalies}</td>
      <td>{#if c.primary_key_candidate}<span>{t('profile.key')}</span>{/if}{#each c.findings as finding (finding)}<span>{t(`profile.${finding}`)}</span>{/each}</td>
    </tr>{/each}</tbody>
  </table></div>
</section>
<style>
  .profile { grid-column: 1 / -1; min-width: 0; padding: 16px; border: 1px solid var(--line); border-radius: var(--r-control); }
  h2 { font-size: 1rem; margin: 0 0 8px; } p { color: var(--muted); font-size: .8125rem; margin: 4px 0; }
  .scroll { overflow-x: auto; } table { width: 100%; min-width: 640px; border-collapse: collapse; font-size: .8125rem; }
  th, td { text-align: left; padding: 8px; border-bottom: 1px solid var(--line); } td span { display: block; } th { white-space: nowrap; } td:last-child { min-width: 160px; }
</style>
