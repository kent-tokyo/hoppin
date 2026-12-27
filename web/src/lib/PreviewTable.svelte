<script lang="ts">
  // The rows as Hoppin reads them, with sorting and filtering on screen.
  import ListFilter from '@lucide/svelte/icons/list-filter';
  import X from '@lucide/svelte/icons/x';
  import FilterRow from './FilterRow.svelte';
  import SortButton from './SortButton.svelte';
  import { i18n } from './i18n.svelte';
  import { ariaSort, filterRows, nextSort, sortRows, type SortState } from './table';

  type Row = { line: number; fields: string[] };

  let {
    title,
    titleId,
    headers,
    columns,
    sample,
    total,
    numeric,
    cells,
    collate,
    lang,
    flagged,
    filtering = $bindable(),
  }: {
    title: string;
    titleId: string;
    headers: string[];
    columns: { type: string }[];
    sample: Row[];
    total: number;
    numeric: Set<number>;
    /** The cells shown for a row. */
    cells: (row: Row) => string[];
    /** Language whose order sorting follows. */
    collate: string;
    /** Language of the data, when it differs from the page. */
    lang?: string;
    /** Lines to mark as broken. */
    flagged?: Set<number>;
    filtering: boolean;
  } = $props();

  const t = i18n.t;

  // New rows start unsorted and unfiltered.
  let sort: SortState = $state(null);
  let filters: string[] = $state([]);
  $effect(() => {
    void sample;
    sort = null;
    filters = [];
  });
  const filtered = $derived(filters.some((f) => f?.trim()));
  const rows = $derived.by(() => {
    const cell = (r: Row, c: number) => r.fields[c] ?? '';
    return sortRows(filterRows(sample, filters, cell), sort, cell, collate);
  });
</script>

<section class="panel table-panel" aria-labelledby={titleId}>
  <div class="panel-head">
    <h2 id={titleId}>{title}</h2>
    <span class="count mono tabular">
      {#if filtered}
        {t('tbl.matched', { shown: i18n.number(rows.length), total: i18n.number(sample.length) })}
      {:else}
        {t('preview.count', { shown: i18n.number(sample.length), total: i18n.number(total) })}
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
          {#each headers as h, i (i)}
            <th scope="col" class:num={numeric.has(i)} aria-sort={ariaSort(sort, i)}>
              <SortButton
                name={h}
                type={t(`type.${columns[i]?.type ?? 'string'}`)}
                col={i}
                {sort}
                onsort={(c) => (sort = nextSort(sort, c))}
              />
            </th>
          {/each}
        </tr>
        {#if filtering}
          <FilterRow names={headers} bind:filters {numeric} />
        {/if}
      </thead>
      <tbody>
        {#each rows as row (row.line)}
          <tr class:flag={flagged?.has(row.line)}>
            <td class="ln mono tabular">{row.line}</td>
            {#each cells(row) as f, i (i)}
              <td class:num={numeric.has(i)}>{f}</td>
            {/each}
          </tr>
        {/each}
      </tbody>
    </table>
    {#if filtered && !rows.length}<p class="no-match">{t('tbl.none')}</p>{/if}
  </div>
</section>

<style>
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
</style>
