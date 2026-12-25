<script lang="ts">
  import { Workflow } from '@lucide/svelte';
  import { startPipeline } from './starter';
  import { onMount } from 'svelte';
  import { FileUp, TriangleAlert, CircleCheck, ListFilter, X } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { listenForDrops } from './drop';
  import SortButton from './SortButton.svelte';
  import FilterRow from './FilterRow.svelte';
  import { ariaSort, filterRows, nextSort, sortRows, type SortState } from './table';
  import {
    DELIMITERS,
    ENCODINGS,
    dataLang,
    encodingLabel,
    formatPeriod,
    humanBytes,
    type Issue,
    type Preview,
    type ReadOptions,
  } from './api';

  let {
    file,
    preview,
    loading,
    error,
    options,
    onreread,
    onreset,
    onchoose,
  }: {
    file: File;
    preview: Preview | null;
    loading: boolean;
    error: string;
    options: ReadOptions;
    onreread: (o: ReadOptions) => void;
    onreset: () => void;
    onchoose: (f: File) => void;
  } = $props();

  const t = i18n.t;
  let over = $state(false);
  onMount(() => listenForDrops(onchoose, (v) => (over = v)));

  const p = $derived(preview);
  const lang = $derived(p ? dataLang(p.encoding, i18n.locale) : i18n.locale);
  const numeric = $derived(new Set(p?.columns.flatMap((c, i) => (c.type === 'integer' || c.type === 'decimal' ? [i] : [])) ?? []));
  const mojibakeLines = $derived(new Set(p?.mojibake_examples.map((m) => m.line) ?? []));
  // The CLI's own hint about an uncertain guess is replaced by one that points at the picker.
  const lowConfidence = $derived(p?.encoding_confidence === 'low' && !options.encoding);
  const issues = $derived(p?.issues.filter((i) => i.code !== 'encoding_uncertain') ?? []);
  const issueCount = $derived(issues.length + (lowConfidence ? 1 : 0));

  // Sorting and filtering of the rows on screen; a new preview starts over.
  let sort: SortState = $state(null);
  let filtering = $state(false);
  let filters: string[] = $state([]);
  $effect(() => {
    void p;
    sort = null;
    filters = [];
  });
  const filtered = $derived(filters.some((f) => f?.trim()));
  const rows = $derived.by(() => {
    if (!p) return [];
    const cell = (r: Preview['sample'][number], c: number) => r.fields[c] ?? '';
    return sortRows(filterRows(p.sample, filters, cell), sort, cell, lang);
  });

  /** The issue in the UI language, or its English text when the code is new. */
  function issueText(i: Issue): string {
    const key = `msg.${i.code}`;
    if (!i18n.has(key)) return i.text;
    const params: Record<string, string> = { ...i.params };
    if (params.type) params.type = t(`type.${params.type}`);
    if (params.encoding) params.encoding = encodingLabel(params.encoding);
    return t(key, params);
  }

  function reason(r: string): string {
    const key = `reason.${r}`;
    return i18n.has(key) ? t(key) : r;
  }

  function precision(c: Preview['columns'][number]): string {
    if (c.type === 'decimal' || c.type === 'integer') {
      return t('columns.precision', { p: Math.max(c.max_precision, 1), s: c.max_scale });
    }
    return c.max_chars ? `${t('columns.maxlen')} ${i18n.number(c.max_chars)}` : '';
  }
</script>

<section class="result" class:over aria-busy={loading}>
  <header class="head">
    <div class="title">
      <h1 lang={lang}>{file.name}</h1>
      <p class="meta mono tabular">
        {#if p?.period}<span>{t('result.period', { period: formatPeriod(p.period) })}</span>{/if}
        <span>{humanBytes(p?.bytes ?? file.size, i18n.locale)}</span>
        {#if p}<span>{t('result.readIn', { ms: i18n.number(p.elapsed_ms) })}</span>{/if}
        {#if loading}<span class="loading">{t('loading')}</span>{/if}
      </p>
    </div>
    {#if p}
      <button
        class="btn primary"
        title={t('result.makeHint')}
        onclick={() =>
          startPipeline('csv-input', t('st.csv-input'), { file: file.name, encoding: p.encoding, delimiter: p.delimiter_char, header: p.header }, () => confirm(t('pe.newConfirm')))}
      >
        <Workflow size={16} strokeWidth={1.5} />{t('result.make')}
      </button>
    {/if}
    <button class="btn" onclick={onreset}>
      <FileUp size={16} strokeWidth={1.5} />
      {t('result.another')}
    </button>
  </header>

  {#if error}
    <div class="error" role="alert">
      <TriangleAlert size={18} strokeWidth={1.5} />
      <div>
        <h2>{t('error.title')}</h2>
        <p class="mono">{error}</p>
      </div>
    </div>
  {/if}

  {#if p}
    <div class="grid">
      <div class="main">
        <dl class="stats">
          <div>
            <dt>{t('stat.rows')}</dt>
            <dd class="tabular">{i18n.number(p.rows)}</dd>
          </div>
          <div>
            <dt>{t('stat.columns')}</dt>
            <dd class="tabular">{i18n.number(p.headers.length)}</dd>
          </div>
          <div class:bad={p.invalid_rows > 0}>
            <dt>{t('stat.invalid')}</dt>
            <dd class="tabular">{i18n.number(p.invalid_rows)}</dd>
          </div>
          <div class:bad={p.mojibake_rows > 0}>
            <dt>{t('stat.mojibake')}</dt>
            <dd class="tabular">{i18n.number(p.mojibake_rows)}</dd>
          </div>
        </dl>

        <section class="panel table-panel" aria-labelledby="preview-title">
          <div class="panel-head">
            <h2 id="preview-title">{t('preview.title')}</h2>
            <span class="count mono tabular">
              {#if filtered}
                {t('tbl.matched', { shown: i18n.number(rows.length), total: i18n.number(p.sample.length) })}
              {:else}
                {t('preview.count', { shown: i18n.number(p.sample.length), total: i18n.number(p.rows) })}
              {/if}
            </span>
            <div class="table-tools">
              {#if filtered}
                <button class="btn ghost sm" onclick={() => (filters = [])}>
                  <X size={14} strokeWidth={1.5} />{t('tbl.clear')}
                </button>
              {/if}
              <button
                class="btn sm"
                class:secondary={filtering}
                aria-pressed={filtering}
                title={t('tbl.note')}
                onclick={() => (filtering = !filtering)}
              >
                <ListFilter size={14} strokeWidth={1.5} />{t('tbl.filter')}
              </button>
            </div>
          </div>
          <div class="scroll">
            <table class="data" {lang}>
              <thead>
                <tr>
                  <th class="ln mono" scope="col">{t('preview.line')}</th>
                  {#each p.headers as h, i (i)}
                    <th scope="col" class:num={numeric.has(i)} aria-sort={ariaSort(sort, i)}>
                      <SortButton
                        name={h}
                        type={t(`type.${p.columns[i]?.type ?? 'string'}`)}
                        col={i}
                        {sort}
                        onsort={(c) => (sort = nextSort(sort, c))}
                      />
                    </th>
                  {/each}
                </tr>
                {#if filtering}
                  <FilterRow names={p.headers} bind:filters {numeric} />
                {/if}
              </thead>
              <tbody>
                {#each rows as row (row.line)}
                  <tr class:flag={mojibakeLines.has(row.line)}>
                    <td class="ln mono tabular">{row.line}</td>
                    {#each row.fields as f, i (i)}
                      <td class:num={numeric.has(i)}>{f}</td>
                    {/each}
                  </tr>
                {/each}
              </tbody>
            </table>
            {#if filtered && !rows.length}<p class="no-match">{t('tbl.none')}</p>{/if}
          </div>
        </section>
      </div>

      <aside class="side">
        <!-- The seal: how this file was read. -->
        <div class="seal-card">
          <div class="seal" data-confidence={p.encoding_confidence}>
            <span class="seal-label">{t('stamp.label')}</span>
            <span class="seal-enc mono">{encodingLabel(p.encoding)}</span>
            <span class="seal-conf">{t(`conf.${p.encoding_confidence}`)}</span>
          </div>
          <div class="seal-text">
            <p>{reason(p.encoding_reason)}</p>
            {#if p.encoding_alternatives.length}
              <p class="muted">
                {t('alternatives', { list: p.encoding_alternatives.map(encodingLabel).join(', ') })}
              </p>
            {/if}
            <p class="muted">
              {t(`delim.${p.delimiter_char}`)} · {p.header ? t('header.yes') : t('header.no')}
            </p>
          </div>
        </div>

        <section class="panel" aria-labelledby="opt-title">
          <h2 id="opt-title">{t('opt.title')}</h2>
          <label class="field">
            <span>{t('opt.encoding')}</span>
            <select
              class="select"
              value={options.encoding}
              onchange={(e) => onreread({ ...options, encoding: (e.currentTarget as HTMLSelectElement).value })}
            >
              <option value="">
                {options.encoding ? t('opt.auto') : t('opt.auto.value', { value: encodingLabel(p.encoding) })}
              </option>
              {#each ENCODINGS as [v, label] (v)}
                <option value={v}>{label}</option>
              {/each}
            </select>
          </label>
          <label class="field">
            <span>{t('opt.delimiter')}</span>
            <select
              class="select"
              value={options.delimiter}
              onchange={(e) => onreread({ ...options, delimiter: (e.currentTarget as HTMLSelectElement).value })}
            >
              <option value="">
                {options.delimiter ? t('opt.auto') : t('opt.auto.value', { value: t(`delim.${p.delimiter_char}`) })}
              </option>
              {#each DELIMITERS as d (d)}
                <option value={d}>{t(`delim.${d}`)}</option>
              {/each}
            </select>
          </label>
        </section>

        <section class="panel" aria-labelledby="issues-title">
          <h2 id="issues-title">
            {t('issues.title')}
            {#if issueCount}<span class="count mono tabular">{issueCount}</span>{/if}
          </h2>
          {#if issueCount === 0}
            <p class="ok"><CircleCheck size={16} strokeWidth={1.5} />{t('issues.none')}</p>
          {:else}
            <ul class="issues">
              {#if lowConfidence}
                <li class="caution">{t('issues.lowconf')}</li>
              {/if}
              {#each issues as issue, i (i)}
                <li class:mono={!i18n.has(`msg.${issue.code}`)}>{issueText(issue)}</li>
              {/each}
            </ul>
          {/if}
        </section>

        <section class="panel" aria-labelledby="cols-title">
          <h2 id="cols-title">{t('columns.title')}</h2>
          <ul class="cols" {lang}>
            {#each p.columns as c, i (i)}
              <li>
                <span class="c-name">{c.name}</span>
                <span class="c-type mono">{t(`type.${c.type}`)}</span>
                <span class="c-meta mono tabular">{precision(c)}</span>
              </li>
            {/each}
          </ul>
        </section>
      </aside>
    </div>
  {/if}

  <div class="release" aria-hidden={!over}>
    <span>{t('drop.release')}</span>
  </div>
</section>

<style>
  .result {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 24px;
  }

  .head {
    display: flex;
    align-items: flex-end;
    gap: 24px;
  }

  .title {
    min-width: 0;
    flex: 1;
  }

  h1 {
    font-size: 28px;
    line-height: 1.25;
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .meta {
    margin-top: 8px;
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    color: var(--muted);
    font-size: 12px;
  }

  .loading {
    color: var(--accent);
  }

  .error {
    display: flex;
    gap: 12px;
    padding: 16px 20px;
    border-radius: var(--r-card);
    background: var(--negative-soft);
    color: var(--negative);
  }
  .error h2 {
    font-size: 14px;
    font-weight: 600;
  }
  .error p {
    color: var(--text);
    font-size: 13px;
    margin-top: 4px;
  }
  .error :global(svg) {
    flex: none;
    margin-top: 2px;
  }

  .grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 320px;
    gap: 24px;
    align-items: start;
    animation: rise 400ms var(--ease) both;
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }

  .main {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
  }

  .stats {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 16px;
    margin: 0;
  }

  .stats > div {
    box-shadow: var(--shadow-xs);
    padding: 16px 20px;
    border-radius: var(--r-card);
    border: 1px solid var(--line);
    background: var(--card);
  }

  dt {
    color: var(--text-2);
    font-size: 13px;
  }

  dd {
    margin: 4px 0 0;
    font-size: 28px;
    line-height: 1.2;
    font-weight: 500;
  }

  .stats .bad dd {
    color: var(--negative);
  }

  .panel {
    box-shadow: var(--shadow-xs);
    border-radius: var(--r-card);
    border: 1px solid var(--line);
    background: var(--card);
    padding: 20px;
  }

  .panel h2,
  .panel-head h2 {
    font-size: 15px;
    font-weight: 600;
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .count {
    margin-left: auto;
    color: var(--muted);
    font-size: 12px;
    font-weight: 400;
  }

  .table-panel {
    padding: 0;
    overflow: hidden;
  }

  .panel-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 16px 20px;
    border-bottom: 1px solid var(--line);
  }

  .scroll {
    overflow: auto;
    max-height: calc(100vh - 360px);
    min-height: 120px;
  }

  /* The preview table: the file as Hoppin reads it. */
  .data {
    border-collapse: separate;
    border-spacing: 0;
    min-width: 100%;
    font-size: 13px;
  }

  .data th,
  .data td {
    padding: 0 16px;
    height: 36px;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
    text-align: left;
    max-width: 320px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .table-tools {
    display: flex;
    gap: 8px;
  }

  .no-match {
    padding: 24px 20px;
    color: var(--muted);
    font-size: 13px;
  }

  .data thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    height: 52px;
    background: var(--card);
    font-weight: 500;
    vertical-align: middle;
    border-bottom: 1px solid var(--line-strong);
  }

  .data .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .data .ln {
    position: sticky;
    left: 0;
    width: 1%;
    color: var(--muted);
    font-size: 12px;
    text-align: right;
    background: var(--card);
    border-right: 1px solid var(--line);
  }

  .data thead .ln {
    z-index: 2;
    background: var(--card);
    font-weight: 400;
  }

  .data tbody tr:hover td {
    background: var(--raised);
  }

  .data tbody tr.flag td {
    background: var(--negative-soft);
  }
  .data tbody tr.flag .ln {
    color: var(--negative);
    box-shadow: inset 2px 0 0 var(--negative);
  }

  .side {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .side .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  /* Signature: a seal in vermilion ink, the way business forms are checked. */
  .seal-card {
    box-shadow: var(--shadow-xs);
    display: flex;
    gap: 20px;
    align-items: center;
    padding: 20px;
    border-radius: var(--r-card);
    border: 1px solid var(--line);
    background: var(--card);
  }

  .seal {
    flex: none;
    width: 112px;
    min-height: 112px;
    padding: 12px 8px;
    border-radius: 12px;
    border: 2px solid var(--accent);
    outline: 1px solid var(--accent);
    outline-offset: -6px;
    color: var(--accent);
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    text-align: center;
    transform: rotate(-3deg);
  }

  .seal[data-confidence='low'] {
    border-style: dashed;
    outline-style: dashed;
  }

  .seal-label,
  .seal-conf {
    font-size: 12px;
    line-height: 1.3;
  }

  .seal-enc {
    font-size: 15px;
    font-weight: 500;
    line-height: 1.25;
    overflow-wrap: anywhere;
  }

  .seal-text {
    display: flex;
    flex-direction: column;
    gap: 8px;
    font-size: 13px;
    min-width: 0;
  }

  .muted {
    color: var(--muted);
  }

  .field {
    display: grid;
    gap: 4px;
    font-size: 13px;
    color: var(--text-2);
  }

  .field .select {
    width: 100%;
    color: var(--text);
  }

  .ok {
    display: flex;
    gap: 8px;
    color: var(--text-2);
    font-size: 13px;
  }
  .ok :global(svg) {
    flex: none;
    margin-top: 3px;
    color: var(--positive);
  }

  .issues,
  .cols {
    list-style: none;
    margin: 0;
    padding: 0;
    font-size: 13px;
  }

  .issues li {
    padding: 8px 0;
    border-top: 1px solid var(--line);
    color: var(--text-2);
    overflow-wrap: anywhere;
  }
  .issues li.caution {
    color: var(--caution);
  }
  .issues li.mono {
    font-size: 12px;
  }
  .issues li:first-child {
    border-top: 0;
    padding-top: 0;
  }

  .cols {
    max-height: 360px;
    overflow: auto;
  }

  .cols li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    column-gap: 12px;
    padding: 8px 0;
    border-top: 1px solid var(--line);
  }
  .cols li:first-child {
    border-top: 0;
    padding-top: 0;
  }

  .c-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .c-type {
    color: var(--text-2);
    font-size: 12px;
    text-align: right;
  }

  .c-meta {
    grid-column: 1 / -1;
    color: var(--muted);
    font-size: 11px;
  }

  .release {
    position: absolute;
    inset: -8px;
    border-radius: var(--r-panel);
    border: 1.5px dashed var(--accent);
    background: color-mix(in srgb, var(--bg) 85%, transparent);
    display: grid;
    place-items: center;
    color: var(--accent);
    font-size: 18px;
    font-weight: 500;
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--fast) var(--ease);
    z-index: 5;
  }
  .over .release {
    opacity: 1;
  }

  @media (max-width: 1100px) {
    .grid {
      grid-template-columns: 1fr;
    }
    .side {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));
    }
  }

  @media (max-width: 720px) {
    .head {
      flex-direction: column;
      align-items: stretch;
    }
    .stats {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    h1 {
      font-size: 22px;
    }
  }
</style>
