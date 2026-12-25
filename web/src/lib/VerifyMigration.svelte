<script lang="ts">
  import { i18n } from './i18n.svelte';
  import { verifyMigration, type MigrationReport } from './api';

  const t = i18n.t;
  let path = $state('checks.toml');
  let report = $state<MigrationReport | null>(null);
  let error = $state('');
  let running = $state(false);

  async function run(event: SubmitEvent) {
    event.preventDefault();
    if (running) return;
    running = true;
    report = null;
    error = '';
    try {
      report = await verifyMigration(path);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      running = false;
    }
  }
</script>

<section class="verify" aria-labelledby="verify-title">
  <h2 id="verify-title">{t('verify.title')}</h2>
  <p>{t('verify.hint')}</p>
  <form onsubmit={run}>
    <label>{t('verify.file')} <input type="text" bind:value={path} required /></label>
    <button disabled={running || !path.trim()}>{t(running ? 'verify.running' : 'verify.run')}</button>
  </form>
  {#if error}<p role="alert" class="error">{error}</p>{/if}
  {#if report}
    <p role="status"><strong>{t(`verify.${report.verdict}`)}</strong></p>
    <table>
      <thead><tr><th scope="col">{t('verify.check')}</th><th scope="col">{t('verify.result')}</th></tr></thead>
      <tbody>
        {#each report.checks as check (check.name)}
          <tr>
            <th scope="row"><code>{check.name}</code></th>
            <td>
              {t(`verify.${check.verdict}`)}
              {#if check.error}<p class="error">{check.error}</p>{/if}
              {#if check.report}
                <details><summary>{t('verify.details')}</summary><pre>{JSON.stringify(check.report, null, 2)}</pre></details>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</section>

<style>
  .verify { max-width: 1100px; margin: 28px auto; padding: 24px; border: 1px solid var(--line); border-radius: var(--r-card); background: var(--card); }
  h2 { margin: 0 0 12px; font-size: 1.15rem; }
  p { line-height: 1.5; }
  form { display: flex; align-items: end; gap: 16px; flex-wrap: wrap; }
  label { display: grid; gap: 6px; min-width: 0; font-weight: 600; }
  input { max-width: 100%; font-weight: 400; }
  button { padding: 8px 16px; cursor: pointer; }
  button:disabled { cursor: not-allowed; }
  .error { color: var(--negative); }
  table { border-collapse: collapse; width: 100%; table-layout: fixed; margin-top: 12px; }
  th, td { border: 1px solid var(--line); padding: 8px; text-align: left; vertical-align: top; overflow-wrap: anywhere; }
  th:first-child { width: 8em; }
  pre { white-space: pre-wrap; max-height: 20em; overflow: auto; }
  @media (max-width: 600px) { .verify { margin: 12px 0; padding: 14px; } }
</style>
