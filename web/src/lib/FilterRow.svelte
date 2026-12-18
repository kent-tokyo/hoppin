<script lang="ts">
  // A row of filter boxes under a table's column headers.
  import { i18n } from './i18n.svelte';

  let {
    names,
    filters = $bindable(),
    lead = true,
    numeric,
    top = 52,
  }: { names: string[]; filters: string[]; lead?: boolean; numeric?: Set<number>; top?: number } = $props();

  const t = i18n.t;
</script>

<tr class="filters" style:--filters-top="{top}px">
  {#if lead}<th class="ln" scope="col"></th>{/if}
  {#each names as name, i (i)}
    <th scope="col">
      <input
        class="input sm"
        class:num={numeric?.has(i)}
        type="search"
        data-col={i}
        aria-label={t('tbl.filterCol', { name })}
        title={t('tbl.filterHint')}
        bind:value={filters[i]}
      />
    </th>
  {/each}
</tr>

<style>
  .filters th {
    position: sticky;
    top: var(--filters-top);
    z-index: 1;
    height: auto;
    padding: 6px 8px;
    background: var(--card);
    border-bottom: 1px solid var(--line-strong);
  }

  .filters th.ln {
    left: 0;
    z-index: 2;
  }

  input {
    width: 100%;
    min-width: 72px;
    height: 28px;
    padding: 0 8px;
    font-size: 12px;
  }

  input.num {
    text-align: right;
  }
</style>
