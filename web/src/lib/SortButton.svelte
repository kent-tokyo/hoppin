<script lang="ts">
  // The clickable part of a column header: name, type and the sort mark.
  import { ArrowDown, ArrowUp, ChevronsUpDown } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import type { SortState } from './table';

  let {
    name,
    type = '',
    col,
    sort,
    onsort,
  }: { name: string; type?: string; col: number; sort: SortState; onsort: (col: number) => void } = $props();

  const t = i18n.t;
  const dir = $derived(sort && sort.col === col ? sort.dir : null);
</script>

<button
  type="button"
  class="sort"
  class:on={!!dir}
  data-col={col}
  title={t('tbl.sort', { name })}
  onclick={() => onsort(col)}
>
  <span class="names">
    <span class="col-name">{name}</span>
    {#if type}<span class="col-type mono">{type}</span>{/if}
  </span>
  <span class="mark" aria-hidden="true">
    {#if dir === 'asc'}<ArrowUp size={14} strokeWidth={1.75} />
    {:else if dir === 'desc'}<ArrowDown size={14} strokeWidth={1.75} />
    {:else}<ChevronsUpDown size={14} strokeWidth={1.5} />{/if}
  </span>
</button>

<style>
  .sort {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    margin: -4px -8px;
    padding: 4px 8px;
    color: inherit;
    font: inherit;
    text-align: inherit;
    background: none;
    border: 0;
    border-radius: var(--r-control);
    cursor: pointer;
  }

  :global(th.num) > .sort {
    flex-direction: row-reverse;
  }

  .sort:hover {
    background: var(--raised);
  }

  .names {
    min-width: 0;
  }

  .col-name,
  .col-type {
    display: block;
    line-height: 1.4;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .col-type {
    color: var(--muted);
    font-size: 11px;
    font-weight: 400;
  }

  .mark {
    display: inline-flex;
    flex: none;
    color: var(--muted);
    opacity: 0;
    transition: opacity 150ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .sort:hover .mark,
  .sort:focus-visible .mark,
  .on .mark {
    opacity: 1;
  }

  .on .mark {
    color: var(--text);
  }
</style>
