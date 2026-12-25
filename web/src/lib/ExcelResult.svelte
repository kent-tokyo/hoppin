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
  import { formatPeriod, humanBytes, type Issue } from './api';
  import { parseRange, rangeText, type ExcelOptions, type ExcelPreview, type Rect } from './excel';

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
    preview: ExcelPreview | null;
    loading: boolean;
    error: string;
    options: ExcelOptions;
    onreread: (o: ExcelOptions) => void;
    onreset: () => void;
    onchoose: (f: File) => void;
  } = $props();

  const t = i18n.t;
  let over = $state(false);
  onMount(() => listenForDrops(onchoose, (v) => (over = v)));

  const p = $derived(preview);
  const numeric = $derived(
    new Set(p?.columns.flatMap((c, i) => (c.type === 'integer' || c.type === 'decimal' ? [i] : [])) ?? []),
  );
  const range = $derived(parseRange(p?.range ?? null));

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
    const cell = (r: ExcelPreview['sample'][number], c: number) => r.fields[c] ?? '';
    return sortRows(filterRows(p.sample, filters, cell), sort, cell, i18n.locale);
  });
  const headerFrom = $derived(p?.header_row ?? 0);
  const headerTo = $derived(p?.header_row ? p.header_row + p.header_rows - 1 : 0);

  // The range text being edited; follows the answer until the user types.
  let rangeInput = $state('');
  $effect(() => {
    rangeInput = p?.range ?? '';
  });

  // Dragging over the grid: anchor and current cell (row 1-based, column 0-based).
  let drag = $state<{ r0: number; c0: number; r1: number; c1: number } | null>(null);
  const shown = $derived<Rect | null>(
    drag
      ? {
          r0: Math.min(drag.r0, drag.r1),
          r1: Math.max(drag.r0, drag.r1),
          c0: Math.min(drag.c0, drag.c1),
          c1: Math.max(drag.c0, drag.c1),
        }
      : range,
  );

  function inside(r: number, c: number): boolean {
    const s = shown;
    return !!s && r >= s.r0 && r <= s.r1 && c >= s.c0 && c <= s.c1;
  }

  function start(e: MouseEvent, r: number, c: number) {
    if (e.button !== 0) return;
    e.preventDefault();
    drag = { r0: r, c0: c, r1: r, c1: c };
    window.addEventListener('mouseup', finish, { once: true });
  }

  function extend(r: number, c: number) {
    if (drag) drag = { ...drag, r1: r, c1: c };
  }

  function finish() {
    const d = drag;
    drag = null;
    if (!d || !p || (d.r0 === d.r1 && d.c0 === d.c1)) return;
    const rows = p.grid.rows;
    const r1 = Math.max(d.r0, d.r1);
    const rect: Rect = {
      r0: Math.min(d.r0, d.r1),
      // A selection down to the last row shown, with more below, reaches the end of the sheet.
      r1: p.grid.more_rows && r1 === rows[rows.length - 1]?.row ? Infinity : r1,
      c0: Math.min(d.c0, d.c1),
      c1: Math.max(d.c0, d.c1),
    };
    onreread({ ...options, range: rangeText(rect) });
  }

  function applyRange(e: SubmitEvent) {
    e.preventDefault();
    onreread({ ...options, range: rangeInput.trim() });
  }

  function issueText(i: Issue): string {
    const key = `msg.${i.code}`;
    if (!i18n.has(key)) return i.text;
    const params: Record<string, string> = { ...i.params };
    if (params.format) params.format = formatLabel(params.format);
    if (params.count) params.count = i18n.number(Number(params.count));
    return t(key, params);
  }

  function formatLabel(f: string): string {
    const names: Record<string, string> = {
      xlsx: 'Excel (.xlsx)',
      xlsb: 'Excel (.xlsb)',
      xls: 'Excel 97-2003 (.xls)',
      ods: 'OpenDocument (.ods)',
    };
    if (names[f]) return names[f];
    return i18n.has(`fmt.${f}`) ? t(`fmt.${f}`) : f;
  }

  function cellText(row: string[], i: number): string {
    return row[i] ?? '';
  }

  const headerChoices = $derived(p?.grid.rows.slice(0, 30) ?? []);
</script>

<section class="result" class:over aria-busy={loading}>
  <header class="head">
    <div class="title">
      <h1>{file.name}</h1>
      <p class="meta mono tabular">
        {#if p?.period}<span>{t('result.period', { period: formatPeriod(p.period) })}</span>{/if}
        <span>{humanBytes(p?.bytes ?? file.size, i18n.locale)}</span>
        {#if p}<span>{t('result.readIn', { ms: i18n.number(p.elapsed_ms) })}</span>{/if}
        {#if loading}<span class="loading">{t('loading')}</span>{/if}
      </p>
    </div>
    {#if preview}
      <button
        class="btn primary"
        title={t('result.makeHint')}
        onclick={() =>
          startPipeline('excel-input', t('st.excel-input'), { file: file.name, sheet: preview.sheet, 'header-row': options.header ? (preview.header_row ?? 0) : null, range: options.range }, () => confirm(t('pe.newConfirm')))}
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
        <p>{error}</p>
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
          <div>
            <dt>{t('xl.stat.header')}</dt>
            <dd class="tabular">{p.header_row ?? t('xl.stat.none')}</dd>
          </div>
          <div>
            <dt>{t('xl.stat.range')}</dt>
            <dd class="small" class:mono={!!p.range}>{p.range ?? t('xl.stat.whole')}</dd>
          </div>
        </dl>

        <section class="panel table-panel" aria-labelledby="sheet-title">
          <div class="panel-head">
            <h2 id="sheet-title">{t('xl.grid.title')}</h2>
            <span class="count mono tabular">
              {t('xl.grid.more', { rows: p.grid.rows.length, cols: p.grid.columns.length })}
            </span>
          </div>
          {#if p.grid.rows.length === 0}
            <p class="empty">{t('xl.empty')}</p>
          {:else}
            <p class="hint">{t('xl.grid.hint')}</p>
            <div class="scroll sheet-scroll">
              <table class="sheet" class:dragging={!!drag}>
                <thead>
                  <tr>
                    <th class="corner" scope="col"></th>
                    {#each p.grid.columns as c, ci (ci)}
                      <th scope="col" class="mono" class:sel={!!shown && ci >= shown.c0 && ci <= shown.c1}>{c}</th>
                    {/each}
                  </tr>
                </thead>
                <tbody>
                  {#each p.grid.rows as row, ri (row.row)}
                    {@const gap = ri > 0 && row.row > p.grid.rows[ri - 1].row + 1}
                    {@const isHeader = row.row >= headerFrom && row.row <= headerTo}
                    <tr class:gap class:header={isHeader}>
                      <th scope="row" class="rn mono tabular">
                        {#if isHeader && row.row === headerFrom}<span class="tag">{t('xl.grid.headerTag')}</span>{/if}
                        <button
                          type="button"
                          title={t('xl.header.row', { row: row.row })}
                          onclick={() => onreread({ ...options, header: String(row.row) })}
                        >
                          {row.row}
                        </button>
                      </th>
                      {#each p.grid.columns as _, ci (ci)}
                        {@const k = row.kinds[ci] ?? '-'}
                        <td
                          class:num={k === 'n'}
                          class:err={k === 'e'}
                          class:in={inside(row.row, ci)}
                          onmousedown={(e) => start(e, row.row, ci)}
                          onmouseenter={() => extend(row.row, ci)}
                        >
                          {cellText(row.cells, ci)}
                        </td>
                      {/each}
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
          {#if p.sheets.length > 1}
            <div class="tabs" role="tablist" aria-label={t('xl.sheets')}>
              {#each p.sheets as s (s)}
                <button
                  type="button"
                  role="tab"
                  aria-selected={s === p.sheet}
                  class:active={s === p.sheet}
                  onclick={() => s !== p.sheet && onreread({ ...options, sheet: s, header: '', range: '' })}
                >
                  {s}
                </button>
              {/each}
            </div>
          {/if}
        </section>

        <section class="panel table-panel" aria-labelledby="read-title">
          <div class="panel-head">
            <h2 id="read-title">{t('xl.read.title')}</h2>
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
            <table class="data">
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
                  <tr>
                    <td class="ln mono tabular">{row.line}</td>
                    {#each p.headers as _, i (i)}
                      <td class:num={numeric.has(i)}>{row.fields[i] ?? ''}</td>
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
        <div class="seal-card">
          <div class="seal">
            <span class="seal-label">{t('stamp.label')}</span>
            <span class="seal-enc mono">{formatLabel(p.format)}</span>
            <span class="seal-conf">{t('conf.high')}</span>
          </div>
          <div class="seal-text">
            <p>{t('xl.seal.content')}</p>
            {#if p.disguised_as}<p class="muted">{t('xl.disguised', { ext: p.disguised_as })}</p>{/if}
            <p class="muted">{t('xl.sheet')}: {p.sheet}</p>
          </div>
        </div>

        <section class="panel" aria-labelledby="xopt-title">
          <h2 id="xopt-title">{t('opt.title')}</h2>
          {#if p.sheets.length > 1}
            <label class="field">
              <span>{t('xl.sheet')}</span>
              <select
                class="select"
                value={p.sheet}
                onchange={(e) =>
                  onreread({ ...options, sheet: (e.currentTarget as HTMLSelectElement).value, header: '', range: '' })}
              >
                {#each p.sheets as s (s)}
                  <option value={s}>{s}</option>
                {/each}
              </select>
            </label>
          {/if}
          <label class="field">
            <span>{t('xl.header')}</span>
            <select
              class="select"
              value={options.header}
              onchange={(e) => onreread({ ...options, header: (e.currentTarget as HTMLSelectElement).value })}
            >
              <option value="">
                {!options.header && p.header_row
                  ? t('xl.header.auto.value', { row: p.header_row })
                  : t('xl.header.auto')}
              </option>
              <option value="none">{t('xl.header.none')}</option>
              {#each headerChoices as r (r.row)}
                <option value={String(r.row)}>
                  {t('xl.header.row', { row: r.row })}{r.cells.find((c) => c) ? ` · ${r.cells.find((c) => c)}` : ''}
                </option>
              {/each}
              {#if options.header && options.header !== 'none' && !headerChoices.some((r) => String(r.row) === options.header)}
                <option value={options.header}>{t('xl.header.row', { row: options.header })}</option>
              {/if}
            </select>
          </label>
          <label class="field">
            <span>{t('xl.headerRows')}</span>
            <select
              class="select"
              value={String(options.headerRows)}
              onchange={(e) => onreread({ ...options, headerRows: Number((e.currentTarget as HTMLSelectElement).value) })}
            >
              {#each [1, 2, 3, 4, 5] as n (n)}
                <option value={String(n)}>{n}</option>
              {/each}
            </select>
          </label>
          <form class="field" onsubmit={applyRange}>
            <label for="xl-range">{t('xl.range')}</label>
            <div class="range-row">
              <input
                id="xl-range"
                class="input mono"
                placeholder="B3:F200"
                autocomplete="off"
                spellcheck="false"
                bind:value={rangeInput}
              />
              <button class="btn" type="submit">{t('xl.range.apply')}</button>
            </div>
            <span class="help">{t('xl.range.help')}</span>
            {#if p.range}
              <button type="button" class="link" onclick={() => onreread({ ...options, range: '' })}>
                <X size={14} strokeWidth={1.5} />{t('xl.range.clear')}
              </button>
            {/if}
          </form>
        </section>

        <section class="panel" aria-labelledby="xissues-title">
          <h2 id="xissues-title">
            {t('issues.title')}
            {#if p.issues.length}<span class="count mono tabular">{p.issues.length}</span>{/if}
          </h2>
          {#if p.issues.length === 0}
            <p class="ok"><CircleCheck size={16} strokeWidth={1.5} />{t('issues.none.excel')}</p>
          {:else}
            <ul class="issues">
              {#each p.issues as issue, i (i)}
                <li class:mono={!i18n.has(`msg.${issue.code}`)}>{issueText(issue)}</li>
              {/each}
            </ul>
          {/if}
        </section>

        <section class="panel" aria-labelledby="xcols-title">
          <h2 id="xcols-title">{t('columns.title')}</h2>
          <ul class="cols">
            {#each p.columns as c, i (i)}
              <li>
                <span class="c-name">{c.name}</span>
                <span class="c-type mono">{t(`type.${c.type}`)}</span>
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
    min-width: 0;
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
    overflow-wrap: anywhere;
  }

  dd.small {
    font-size: 20px;
    line-height: 34px;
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

  .hint {
    padding: 8px 20px;
    font-size: 12px;
    color: var(--text-2);
    border-bottom: 1px solid var(--line);
    background: var(--raised);
  }

  .scroll {
    overflow: auto;
    max-height: calc(100vh - 360px);
    min-height: 120px;
  }

  .empty {
    padding: 32px 20px;
    color: var(--muted);
    text-align: center;
  }

  .sheet-scroll {
    max-height: 420px;
  }

  /* The raw sheet, drawn like a spreadsheet: letters on top, numbers on the left. */
  .sheet {
    border-collapse: separate;
    border-spacing: 0;
    font-size: 12px;
    user-select: none;
    cursor: cell;
  }

  .sheet th,
  .sheet td {
    height: 28px;
    padding: 0 8px;
    border-right: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
    max-width: 200px;
    min-width: 56px;
    overflow: hidden;
    text-overflow: ellipsis;
    text-align: left;
    font-weight: 400;
  }

  .sheet thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--card);
    color: var(--muted);
    text-align: center;
    border-bottom: 1px solid var(--line-strong);
  }

  .sheet thead th.sel {
    color: var(--accent);
    box-shadow: inset 0 -2px 0 var(--accent);
  }

  .sheet .corner {
    left: 0;
    z-index: 3;
    min-width: 64px;
  }

  .sheet .rn {
    position: sticky;
    left: 0;
    z-index: 2;
    min-width: 64px;
    padding: 0 4px 0 0;
    background: var(--raised);
    color: var(--muted);
    text-align: right;
    border-right: 1px solid var(--line-strong);
  }

  .rn button {
    border: 0;
    background: none;
    padding: 0 4px;
    height: 24px;
    color: inherit;
    cursor: pointer;
    border-radius: 4px;
    font: inherit;
  }
  .rn button:hover {
    color: var(--accent);
    background: var(--accent-soft);
  }

  .rn .tag {
    float: left;
    margin: 6px 0 0 4px;
    padding: 0 4px;
    border-radius: 4px;
    font-size: 10px;
    line-height: 16px;
    color: var(--on-accent);
    background: var(--accent);
    font-family: var(--font-latin), var(--font-cjk), system-ui, sans-serif;
  }

  /* Rows left out because they are empty: a double rule marks the jump. */
  .sheet tr.gap > * {
    border-top: 3px double var(--line-strong);
  }

  .sheet tr.header td {
    font-weight: 600;
    background: var(--raised);
  }

  .sheet td.num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .sheet td.err {
    color: var(--negative);
  }

  .sheet td.in {
    background: var(--accent-soft);
  }
  .sheet tr.header td.in {
    background: color-mix(in srgb, var(--accent) 16%, var(--card));
  }

  .sheet.dragging td.in {
    background: color-mix(in srgb, var(--accent) 20%, var(--card));
  }

  /* Sheet tabs along the bottom, as in a workbook. */
  .tabs {
    display: flex;
    gap: 2px;
    overflow-x: auto;
    padding: 0 12px;
    border-top: 1px solid var(--line-strong);
    background: var(--raised);
  }

  .tabs button {
    flex: none;
    height: 36px;
    padding: 0 16px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--text-2);
    cursor: pointer;
    white-space: nowrap;
    transition: color var(--fast) var(--ease);
  }
  .tabs button:hover {
    color: var(--text);
  }
  .tabs button.active {
    color: var(--text);
    font-weight: 600;
    background: var(--card);
    border-bottom-color: var(--accent);
  }

  /* The table as Hoppin reads it. */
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

  .table-tools {
    display: flex;
    gap: 8px;
  }

  .no-match {
    padding: 24px 20px;
    color: var(--muted);
    font-size: 13px;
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
    overflow-wrap: anywhere;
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

  .range-row {
    display: flex;
    gap: 8px;
  }

  .input {
    flex: 1;
    min-width: 0;
    height: 36px;
    padding: 0 12px;
    border-radius: var(--r-control);
    border: 1px solid var(--line-strong);
    background: var(--card);
    color: var(--text);
    text-transform: uppercase;
  }
  .input::placeholder {
    color: var(--muted);
  }

  .help {
    color: var(--muted);
    font-size: 12px;
  }

  .link {
    justify-self: start;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    border: 0;
    padding: 0;
    background: none;
    color: var(--accent);
    font-size: 13px;
    cursor: pointer;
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
