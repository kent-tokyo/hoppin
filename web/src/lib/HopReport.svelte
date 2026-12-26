<script lang="ts">
  import { i18n } from './i18n.svelte';
  import { IMPACTS, STATUSES, fraction, parseHopOutputReport, parseHopReport, type HopReport, type HopStatus } from './hopReport';

  const t = i18n.t;
  const PAGE_SIZE = 50;
  const MAX_SIZE = 25 * 1024 * 1024;
  let report = $state<HopReport | null>(null);
  let fileName = $state('');
  let error = $state('');
  let filter = $state<HopStatus | 'all'>('all');
  let search = $state('');
  let page = $state(1);
  let request = 0;
  let outputRequest = 0;
  let output = $state<ReturnType<typeof parseHopOutputReport> | null>(null);
  let outputError = $state('');
  let outputName = $state('');
  const filtered = $derived.by(() => {
    if (!report) return [];
    const query = search.trim().toLocaleLowerCase();
    return report.files.filter((file) => (filter === 'all' || file.status === filter)
      && (!query || [file.path, ...file.reasons, ...file.warnings.map((w) => w.message)].join('\n').toLocaleLowerCase().includes(query)));
  });
  const pages = $derived(Math.max(1, Math.ceil(filtered.length / PAGE_SIZE)));
  const visible = $derived(filtered.slice((page - 1) * PAGE_SIZE, page * PAGE_SIZE));

  async function choose(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    const current = ++request;
    outputRequest++;
    output = null;
    outputError = '';
    outputName = '';
    report = null;
    error = '';
    fileName = file.name;
    page = 1;
    filter = 'all';
    search = '';
    if (file.size > MAX_SIZE) {
      error = t('hm.tooLarge');
      input.value = '';
      return;
    }
    try {
      const result = parseHopReport(await file.text());
      if (current === request) report = result;
    } catch {
      if (current === request) error = t('hm.invalid');
    }
    input.value = '';
  }

  async function chooseOutput(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    const current = ++outputRequest;
    output = null;
    outputError = '';
    outputName = file.name;
    if (file.size > MAX_SIZE) {
      outputError = t('hm.tooLarge');
      input.value = '';
      return;
    }
    try {
      const result = parseHopOutputReport(await file.text());
      if (current === outputRequest) output = result;
    } catch {
      if (current === outputRequest) outputError = t('hm.outputBad');
    }
    input.value = '';
  }

  function percent(n: number, d: number): string {
    const value = fraction(n, d);
    return value === null ? '—' : new Intl.NumberFormat(i18n.locale, { style: 'percent', maximumFractionDigits: 1 }).format(value);
  }
</script>

<section class="report">
  <header>
    <h1>{t('hm.title')}</h1>
    <p class="lead">{t('hm.body')}</p>
  </header>
  <div class="upload">
    <label for="hop-report">{t('hm.choose')}</label>
    <input id="hop-report" type="file" accept=".json,application/json" onchange={choose} />
    <p>{t('hm.command')} <code>hoppin hop analyze --json ./hop-project &gt; hop-report.json</code></p>
    {#if fileName}<p class="filename">{fileName}</p>{/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  </div>

  {#if report}
    <section aria-labelledby="hop-rates">
      <h2 id="hop-rates">{t('hm.rates')}</h2>
      <div class="metrics">
        <article><span>{t('hm.all')}</span><strong>{percent(report.ready, report.total)}</strong><small>{i18n.number(report.ready)} / {i18n.number(report.total)}</small></article>
        <article><span>{t('hm.parsed')}</span><strong>{percent(report.ready, report.parsed)}</strong><small>{i18n.number(report.ready)} / {i18n.number(report.parsed)}</small></article>
        <article><span>{t('hm.warningfree')}</span><strong>{percent(report.warningFree, report.total)}</strong><small>{i18n.number(report.warningFree)} / {i18n.number(report.total)}</small></article>
        <article><span>{t('hm.outputs')}</span>{#if output}<strong>{percent(output.matched, output.total)}</strong><small>{i18n.number(output.matched)} / {i18n.number(output.total)} · {t('hm.outputCases')}</small>{:else}<strong class="unmeasured">{t('hm.notmeasured')}</strong>{/if}</article>
      </div>
    </section>
    <section aria-labelledby="hop-output-tests">
      <h2 id="hop-output-tests">{t('hm.outputCases')}</h2>
      <p class="hint">{t('hm.outputBody')}</p>
      <div class="output-upload">
        <label for="hop-output">{t('hm.outputChoose')}</label>
        <input id="hop-output" type="file" accept=".json,application/json" onchange={chooseOutput} />
        {#if outputName}<span class="filename">{outputName}</span>{/if}
      </div>
      {#if outputError}<p class="error" role="alert">{outputError}</p>{/if}
      {#if output}
        {#if output.cohort}<p class="hint">{output.cohort}</p>{/if}
        <div class="output-metrics">
          <span>{t('hm.outputAll')}: <strong>{percent(output.matched, output.total)}</strong> ({i18n.number(output.matched)} / {i18n.number(output.total)})</span>
          <span>{t('hm.outputExecuted')}: <strong>{percent(output.matched, output.matched + output.failed)}</strong> ({i18n.number(output.matched)} / {i18n.number(output.matched + output.failed)})</span>
          <span>{t('hm.outputCoverage')}: <strong>{percent(output.matched + output.failed, output.total)}</strong> ({i18n.number(output.matched + output.failed)} / {i18n.number(output.total)})</span>
        </div>
        {#if output.issues.length}
          <h3 class="output-issues-heading">{t('hm.outputIssues')}</h3>
          <div class="file-list">
            {#each output.issues as issue (issue.path)}
              <details>
                <summary><span class="path">{issue.path}</span><span class="status">{t(`hm.${issue.status}`)}</span></summary>
                <div class="detail">
                  {#each issue.details as detail}<p class="preserve">{detail}</p>{/each}
                  {#if !issue.details.length}<p>{t('hm.unspecified')}</p>{/if}
                </div>
              </details>
            {/each}
          </div>
        {/if}
      {/if}
    </section>
    <section aria-labelledby="hop-warnings">
      <h2 id="hop-warnings">{t('hm.warnings')}</h2>
      <p class="hint">{t('hm.overlap')}</p>
      <div class="impacts">
        {#each IMPACTS as impact (impact)}
          <div><span>{t(`hm.${impact}`)}</span><strong>{report.impactFiles[impact]}</strong></div>
        {/each}
      </div>
    </section>
    <section aria-labelledby="hop-files">
      <div class="file-head"><h2 id="hop-files">{t('hm.files')}</h2><span>{t('hm.items', { count: filtered.length })}</span></div>
      <div class="filters">
        <label>{t('hm.filter')}
          <select class="select" value={filter} onchange={(event) => { filter = (event.currentTarget as HTMLSelectElement).value as HopStatus | 'all'; page = 1; }}>
            <option value="all">{t('hm.allstatus')}</option>
            {#each STATUSES as status (status)}<option value={status}>{t(`hm.${status}`)} ({report.counts[status]})</option>{/each}
          </select>
        </label>
        <label>{t('hm.search')}<input type="search" bind:value={search} oninput={() => page = 1} /></label>
      </div>
      {#if visible.length === 0}
        <p class="hint">{t('hm.noresults')}</p>
      {:else}
        <div class="file-list">
          {#each visible as file (file.path)}
            <details>
              <summary><span class="path">{file.path}</span><span class="status" data-status={file.status}>{t(`hm.${file.status}`)}</span></summary>
              <div class="detail">
                {#each file.reasons as reason}<p>{reason}</p>{/each}
                {#each file.warnings as warning}<p><strong>{t(`hm.${warning.impact}`)}</strong> <code>{warning.code}</code> — {warning.message || t('hm.unspecified')}</p>{/each}
                {#if !file.reasons.length && !file.warnings.length}<p>{t('hm.unspecified')}</p>{/if}
              </div>
            </details>
          {/each}
        </div>
        <div class="pager">
          <button type="button" class="btn outline" disabled={page <= 1} onclick={() => page--}>{t('hm.previous')}</button>
          <span>{t('hm.page', { page, pages })}</span>
          <button type="button" class="btn outline" disabled={page >= pages} onclick={() => page++}>{t('hm.next')}</button>
        </div>
      {/if}
    </section>
  {/if}
</section>

<style>
  .report { width: 100%; max-width: 1100px; margin: 0 auto; display: grid; gap: 28px; }
  header { display: grid; gap: 6px; }
  h1 { font-size: 1.3rem; }
  .lead, .hint, .filename { color: var(--muted); }
  .upload { display: grid; justify-items: start; gap: 9px; padding: 18px; background: var(--raised); border: 1px solid var(--line); border-radius: var(--r-card); }
  .upload label { font-weight: 600; }
  .upload p, .detail p { overflow-wrap: anywhere; }
  .error { color: var(--negative); }
  .output-upload { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; margin-top: 10px; }
  .output-upload label { font-weight: 600; }
  .output-metrics { display: flex; flex-wrap: wrap; gap: 8px 24px; margin-top: 10px; }
  .output-issues-heading { font-size: 15px; margin: 14px 0 8px; }
  .preserve { white-space: pre-wrap; }
  h2 { font-size: 17px; margin-bottom: 12px; }
  .metrics { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 10px; }
  .metrics article, .impacts div { border: 1px solid var(--line); border-radius: var(--r-card); padding: 14px; display: flex; flex-direction: column; gap: 4px; }
  .metrics span, .impacts span { color: var(--text-2); }
  .metrics strong { font-size: 26px; line-height: 1.25; }
  .metrics strong.unmeasured { font-size: 16px; }
  .metrics small { color: var(--muted); }
  .impacts { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 10px; margin-top: 10px; }
  .impacts strong { font-size: 20px; }
  .file-head, .pager { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .file-head span { color: var(--muted); }
  .filters { display: grid; grid-template-columns: minmax(180px, 1fr) minmax(220px, 2fr); gap: 12px; margin-bottom: 14px; }
  .filters label { display: grid; gap: 4px; color: var(--text-2); }
  .filters input, .filters select { width: 100%; min-height: 38px; border: 1px solid var(--line-strong); border-radius: var(--r-control); padding: 6px 9px; color: var(--text); background: var(--card); }
  .file-list { border: 1px solid var(--line); border-radius: var(--r-card); overflow: hidden; }
  details + details { border-top: 1px solid var(--line); }
  summary { cursor: pointer; padding: 10px 14px; display: flex; justify-content: space-between; align-items: center; gap: 12px; }
  summary::before { content: '▸'; color: var(--muted); }
  details[open] summary::before { content: '▾'; }
  .path { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .status { color: var(--text-2); text-align: right; }
  .status[data-status="unsupported"], .status[data-status="unreadable"] { color: var(--negative); }
  .detail { display: grid; gap: 7px; padding: 0 16px 14px 31px; color: var(--text-2); }
  .detail code { font-size: 12px; }
  .pager { justify-content: flex-end; margin-top: 12px; }
  @media (max-width: 700px) { .metrics, .impacts { grid-template-columns: repeat(2, minmax(0, 1fr)); } .filters { grid-template-columns: 1fr; } summary { align-items: flex-start; } }
</style>
