<script lang="ts">
  import { i18n } from './i18n.svelte';
  import { compareCsvFiles, type CsvComparison } from './csvOutputCompare';
  import { compareCsvOnServer } from './serverCsvCompare';
  import { compareOutputFiles, MAX_LINE_DISPLAY, MAX_OUTPUT_BYTES, OutputCompareError, type Comparison } from './outputCompare';

  const t = i18n.t;
  let before = $state<File | null>(null);
  let after = $state<File | null>(null);
  let result = $state<Comparison | null>(null);
  let csvResult = $state<CsvComparison | null>(null);
  let mode = $state<'text' | 'csv'>('text');
  let separator = $state<',' | '\t'>(',');
  let matching = $state<'order' | 'key'>('order');
  let keyColumn = $state('');
  let error = $state('');
  let running = $state(false);
  let serverCompare = $state(false);
  let serverUsed = $state(false);
  let controller: AbortController | null = null;
  let request = 0;

  function choose(which: 'before' | 'after', file: File | null) {
    if (which === 'before') before = file;
    else after = file;
    request++;
    controller?.abort();
    controller = null;
    serverUsed = false;
    result = null;
    csvResult = null;
    error = '';
    running = false;
  }

  function resetComparison() {
    request++;
    controller?.abort();
    controller = null;
    serverUsed = false;
    result = null;
    csvResult = null;
    error = '';
    running = false;
  }

  async function compare() {
    if (!before || !after || running) return;
    const id = ++request;
    running = true;
    result = null;
    csvResult = null;
    error = '';
    try {
      if (mode === 'csv') {
        const useServer = serverCompare || before.size > MAX_OUTPUT_BYTES || after.size > MAX_OUTPUT_BYTES;
        serverUsed = useServer;
        controller = useServer ? new AbortController() : null;
        const answer = useServer
          ? await compareCsvOnServer(before, after, separator, matching === 'key' ? keyColumn : undefined, controller?.signal)
          : await compareCsvFiles(before, after, separator, matching === 'key' ? keyColumn : undefined);
        if (id === request) csvResult = answer;
      } else {
        const answer = await compareOutputFiles(before, after);
        if (id === request) result = answer;
      }
    } catch (e) {
      if (id === request) error = e instanceof OutputCompareError ? t(`outputDiff.${e.code}`) : t('outputDiff.readError');
    } finally {
      if (id === request) running = false;
    }
  }

  function display(value: string) {
    let shown = '';
    let count = 0;
    for (const character of value) {
      if (count++ === MAX_LINE_DISPLAY) return shown + '…';
      shown += character;
    }
    return value;
  }
</script>

<section class="output-compare" aria-labelledby="output-title">
  <h1 id="output-title">{t('outputDiff.title')}</h1>
  <p>{t(mode === 'text' ? 'outputDiff.hint' : 'outputDiff.csvHint')}</p>
  <div class="files">
    <label>{t('outputDiff.mode')}
      <select bind:value={mode} onchange={resetComparison}>
        <option value="text">{t('outputDiff.textMode')}</option>
        <option value="csv">{t('outputDiff.csvMode')}</option>
      </select>
    </label>
    {#if mode === 'csv'}
      <label>{t('outputDiff.delimiter')}
        <select bind:value={separator} onchange={resetComparison}>
          <option value=",">{t('outputDiff.comma')}</option>
          <option value={'\t'}>{t('outputDiff.tab')}</option>
        </select>
      </label>
      <label>{t('outputDiff.matching')}
        <select bind:value={matching} onchange={resetComparison}>
          <option value="order">{t('outputDiff.matchOrder')}</option>
          <option value="key">{t('outputDiff.matchKey')}</option>
        </select>
      </label>
      <label><input type="checkbox" bind:checked={serverCompare} onchange={resetComparison} /> {t('outputDiff.csvServerOption')}</label>
      {#if matching === 'key'}
        <label>{t('outputDiff.keyColumn')} <input type="text" bind:value={keyColumn} oninput={resetComparison} /></label>
      {/if}
    {/if}
    {#if mode === 'csv' && (serverCompare || (before?.size ?? 0) > MAX_OUTPUT_BYTES || (after?.size ?? 0) > MAX_OUTPUT_BYTES)}
      <p>{t('outputDiff.csvServerNotice')}</p>
    {/if}
    <label>{t('outputDiff.before')} <input type="file" onchange={e => choose('before', e.currentTarget.files?.[0] ?? null)} /></label>
    <label>{t('outputDiff.after')} <input type="file" onchange={e => choose('after', e.currentTarget.files?.[0] ?? null)} /></label>
    <button class="compare" onclick={compare} disabled={!before || !after || running}>{t('outputDiff.compare')}</button>
  </div>
  {#if error}<p role="alert" class="error">{error}</p>{/if}
  {#if csvResult}
    {#if csvResult.differing === 0}
      <p role="status">{t('outputDiff.same')}</p>
    {:else}
      <p role="status">{t('outputDiff.csvCount', { n: i18n.number(csvResult.differing), shown: i18n.number(csvResult.differences.length) })}</p>
      {#if !csvResult.headersMatch}<p>{t('outputDiff.headersDiffer')}</p>{/if}
      <p>{t(serverUsed ? 'outputDiff.csvServerClipped' : 'outputDiff.csvClipped')}</p>
      {#if matching === 'key' && !serverUsed}<p>{t('outputDiff.keyRows')}</p>{/if}
      <div class="table-wrap"><table>
        <thead><tr><th scope="col">{t('outputDiff.record')}</th>{#if matching === 'key'}<th scope="col">{t('outputDiff.keyValue')}</th>{/if}<th scope="col">{t('outputDiff.column')}</th><th scope="col">{t('outputDiff.before')}</th><th scope="col">{t('outputDiff.after')}</th></tr></thead>
        <tbody>{#each csvResult.differences as d, index (index)}
          <tr>
            <th scope="row">{d.kind === 'header' ? t('outputDiff.header') : d.row ?? '—'}</th>
            {#if matching === 'key'}<td>{#if d.key !== undefined}<code>{display(d.key)}</code>{/if}</td>{/if}
            <td>{#if d.column !== null}{#if d.name !== null}<code>{display(d.name)}</code> {/if}(#{d.column}){/if}</td>
            <td>{#if d.before === null}<i>{t('outputDiff.missing')}</i>{:else if d.kind === 'missing-after'}<i>{t('outputDiff.present')}</i>{:else}<code>{display(d.before)}</code>{/if}</td>
            <td>{#if d.after === null}<i>{t('outputDiff.missing')}</i>{:else if d.kind === 'missing-before'}<i>{t('outputDiff.present')}</i>{:else}<code>{display(d.after)}</code>{/if}</td>
          </tr>
        {/each}</tbody>
      </table></div>
    {/if}
  {/if}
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
  .error { color: var(--negative); }
  .table-wrap { overflow-x: auto; }
  table { border-collapse: collapse; width: 100%; table-layout: fixed; }
  th, td { border: 1px solid var(--line); padding: 8px; text-align: left; vertical-align: top; overflow-wrap: anywhere; }
  th:first-child { width: 5em; }
  code { white-space: pre-wrap; }
  @media (max-width: 600px) { .output-compare { margin: 12px 0; padding: 14px; } .table-wrap { min-width: 0; } table { min-width: 550px; } }
</style>
