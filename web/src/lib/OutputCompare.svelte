<script lang="ts">
  import { i18n } from './i18n.svelte';
  import { compareOutputFiles, MAX_LINE_DISPLAY, OutputCompareError, type Comparison } from './outputCompare';

  const t = i18n.t;
  let before = $state<File | null>(null);
  let after = $state<File | null>(null);
  let result = $state<Comparison | null>(null);
  let error = $state('');
  let running = $state(false);
  let request = 0;

  function choose(which: 'before' | 'after', file: File | null) {
    if (which === 'before') before = file;
    else after = file;
    request++;
    result = null;
    error = '';
    running = false;
  }

  async function compare() {
    if (!before || !after || running) return;
    const id = ++request;
    running = true;
    result = null;
    error = '';
    try {
      const answer = await compareOutputFiles(before, after);
      if (id === request) result = answer;
    } catch (e) {
      if (id === request) error = e instanceof OutputCompareError ? t(`outputDiff.${e.code}`) : t('outputDiff.readError');
    } finally {
      if (id === request) running = false;
    }
  }

  const display = (value: string) => value.length > MAX_LINE_DISPLAY ? value.slice(0, MAX_LINE_DISPLAY) + '…' : value;
</script>

<section class="output-compare" aria-labelledby="output-title">
  <h1 id="output-title">{t('outputDiff.title')}</h1>
  <p>{t('outputDiff.hint')}</p>
  <div class="files">
    <label>{t('outputDiff.before')} <input type="file" onchange={e => choose('before', e.currentTarget.files?.[0] ?? null)} /></label>
    <label>{t('outputDiff.after')} <input type="file" onchange={e => choose('after', e.currentTarget.files?.[0] ?? null)} /></label>
    <button class="compare" onclick={compare} disabled={!before || !after || running}>{t('outputDiff.compare')}</button>
  </div>
  {#if error}<p role="alert" class="error">{error}</p>{/if}
  {#if result}
    {#if result.differingLines === 0}
      <p role="status">{t('outputDiff.same')}</p>
    {:else}
      <p role="status">{t('outputDiff.count', { n: i18n.number(result.differingLines), shown: i18n.number(result.differences.length) })}</p>
      <p>{t('outputDiff.clipped')}</p>
      <div class="table-wrap">
        <table>
          <thead><tr><th scope="col">{t('outputDiff.line')}</th><th scope="col">{t('outputDiff.before')}</th><th scope="col">{t('outputDiff.after')}</th></tr></thead>
          <tbody>
            {#each result.differences as d (d.line)}
              <tr><th scope="row">{d.line}</th><td>{#if d.before === null}<i>{t('outputDiff.missing')}</i>{:else}<code>{display(d.before)}</code>{/if}</td><td>{#if d.after === null}<i>{t('outputDiff.missing')}</i>{:else}<code>{display(d.after)}</code>{/if}</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
</section>

<style>
  .output-compare { max-width: 1100px; margin: 28px auto; padding: 24px; border: 1px solid var(--line); border-radius: var(--r-card); background: var(--card); }
  h1 { margin: 0 0 12px; font-size: 1.3rem; }
  p { line-height: 1.5; }
  .files { display: flex; align-items: end; gap: 16px; flex-wrap: wrap; }
  label { display: grid; gap: 6px; min-width: 0; font-weight: 600; }
  input { max-width: 100%; font-weight: 400; }
  .compare { padding: 8px 16px; cursor: pointer; }
  .compare:disabled { cursor: not-allowed; }
  .error { color: #9e2222; }
  .table-wrap { overflow-x: auto; }
  table { border-collapse: collapse; width: 100%; table-layout: fixed; }
  th, td { border: 1px solid var(--line); padding: 8px; text-align: left; vertical-align: top; overflow-wrap: anywhere; }
  th:first-child { width: 5em; }
  code { white-space: pre-wrap; }
  @media (max-width: 600px) { .output-compare { margin: 12px 0; padding: 14px; } .table-wrap { min-width: 0; } table { min-width: 550px; } }
</style>
