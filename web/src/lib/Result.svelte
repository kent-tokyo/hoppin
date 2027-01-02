<script lang="ts">
  import SchemaDrift from './SchemaDrift.svelte';
  import DataProfile from './DataProfile.svelte';
  import PreviewTable from './PreviewTable.svelte';
  import { Workflow } from '@lucide/svelte';
  import { startPipeline } from './starter';
  import { onMount } from 'svelte';
  import { FileUp, TriangleAlert, CircleCheck } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { listenForDrops } from './drop';
  import {
    DELIMITERS,
    ENCODINGS,
    dataLang,
    encodingLabel,
    formatPeriod,
    humanBytes,
    type Issue,
    type Preview, type LineList,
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

  // Whether the preview shows its filter boxes; kept from one preview to the next.
  let filtering = $state(false);
  let contract = $state<Record<string, unknown>|null>(null);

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

  let skipTotals = $state(false);
  const layoutLines = $derived<[string, LineList][]>(
    p?.layout
      ? [
          ['layout.preamble', p.layout.preamble],
          ['layout.repeated', p.layout.repeated_header],
          ['layout.footer', p.layout.footer],
          ['layout.totals', p.layout.possible_totals],
          ['layout.invalid', p.layout.invalid],
        ]
      : [],
  );

  function lineText(l: LineList): string {
    return l.count > l.lines.length ? `${l.lines.join(', ')}, …` : l.lines.join(', ');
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
          startPipeline('csv-input', t('st.csv-input'), { file: file.name, encoding: p.encoding, delimiter: p.delimiter_char, header: p.header }, () => confirm(t('pe.newConfirm')), contract)}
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

        {#if p.schema}<SchemaDrift schema={p.schema} oncontract={v=>contract=v} />{/if}
        {#if p.profile}<DataProfile report={p.profile} onresample={profile=>onreread({...options,...profile})} />{/if}
<PreviewTable
          title={t('preview.title')}
          titleId="preview-title"
          headers={p.headers}
          columns={p.columns}
          sample={p.sample}
          total={p.rows}
          {numeric}
          cells={(row) => row.fields}
          collate={lang}
          {lang}
          flagged={mojibakeLines}
          bind:filtering
        />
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

        {#if p.layout}
          <section class="panel" aria-labelledby="layout-title">
            <h2 id="layout-title">{t('layout.title')}</h2>
            <p class="help">{t('layout.hint')}</p>
            <ul class="issues">
              <li>{t('layout.header', { lines: p.layout.header_lines.join(', ') || '-' })}</li>
              <li>{t('layout.rows', { count: i18n.number(p.layout.data) })}</li>
              {#each layoutLines as [key, list] (key)}
                {#if list.count > 0}
                  <li class:caution={key === 'layout.totals' || key === 'layout.invalid'}>
                    {t(key, { count: i18n.number(list.count), lines: lineText(list) })}
                  </li>
                {/if}
              {/each}
            </ul>
            {#if p.layout.possible_totals.count > 0}
              <label class="check">
                <input type="checkbox" bind:checked={skipTotals} />
                <span>{t('layout.skipTotals')}</span>
              </label>
            {/if}
            <button
              class="btn"
              onclick={() =>
                startPipeline('csv-input', t('st.csv-input'), { file: file.name, encoding: p.encoding, structure: 'auto', 'skip-total-rows': skipTotals || undefined }, () => confirm(t('pe.newConfirm')), contract)}
            >
              <Workflow size={16} strokeWidth={1.5} />{t('layout.make')}
            </button>
          </section>
        {/if}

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

  .panel h2 {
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
