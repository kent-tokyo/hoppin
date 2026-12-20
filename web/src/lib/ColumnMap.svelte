<script lang="ts">
  // The `columns` of a select, remove, rename or cast step, as a table of the
  // columns that come into the step.
  import { RefreshCw } from '@lucide/svelte';
  import { tick } from 'svelte';
  import { i18n } from './i18n.svelte';
  import { suggestColumnNames } from './columnSuggestions';
  import { selectVisibleColumns } from './columnSelection';
  import { CAST_TYPES, COLUMN_STEPS, listToml, matchesAll, stringList, stringTable, tableToml } from './pipeline';

  interface Props {
    type: string;
    /** The `columns` setting, inline TOML. */
    value: string;
    /** The step the rows come from; null when nothing is connected. */
    from: string | null;
    /** The columns coming in, once read. */
    columns: { name: string; type: string }[] | null;
    reading: boolean;
    error: string;
    onread: () => void;
    onchange: (value: string) => void;
  }

  let { type, value, from, columns, reading, error, onread, onchange }: Props = $props();
  const t = i18n.t;
  const mode = $derived(COLUMN_STEPS[type]);
  const list = $derived(mode === 'keep' || mode === 'drop' ? stringList(value) : null);
  const table = $derived(mode === 'name' || mode === 'type' ? stringTable(value) : null);
  /** The setting cannot be shown as a table (hand-written TOML of another shape). */
  const raw = $derived(list === null && table === null);
  const names = $derived(columns?.map((c) => c.name) ?? []);
  let query = $state('');
  const visible = $derived((columns ?? []).filter((column) => matchesAll(query, column.name)));
  let targets = $state('');
  let suggestionMessage = $state('');
  let dragging = $state<number | null>(null);
  let orderList = $state<HTMLOListElement>();

  async function move(from: number, to: number, focusDirection?: 'up' | 'down') {
    if (!list || from === to || from < 0 || to < 0 || from >= list.length || to >= list.length) return;
    const next = [...list];
    const [item] = next.splice(from, 1);
    next.splice(to, 0, item);
    onchange(listToml(next));
    if (focusDirection) {
      await tick();
      const row = orderList?.children[to];
      const preferred = row?.querySelector<HTMLButtonElement>(`button[data-direction="${focusDirection}"]`);
      const fallback = row?.querySelector<HTMLButtonElement>('button:not(:disabled)');
      (preferred && !preferred.disabled ? preferred : fallback)?.focus();
    }
  }
  function suggest() {
    if (!table || !columns) return;
    const result = suggestColumnNames(names, targets, table);
    if (result.added) onchange(tableToml(result.pairs));
    suggestionMessage = result.added ? t('pe.suggest.added', { n: i18n.number(result.added) }) : t('pe.suggest.none');
  }
  /** Columns named in the setting that do not come in. */
  const missing = $derived(
    (list ?? table?.map(([k]) => k) ?? []).filter((n) => columns && !names.includes(n)),
  );

  function toggleVisible(on: boolean) {
    if (!list) return;
    const next = selectVisibleColumns(list, visible.map((column) => column.name), on);
    if (JSON.stringify(next) !== JSON.stringify(list)) onchange(listToml(next));
  }

  function toggle(name: string, on: boolean) {
    const xs = (list ?? []).filter((x) => x !== name);
    if (on) {
      // Keep the order written; a new column goes where it comes in.
      const at = xs.findIndex((x) => names.indexOf(x) > names.indexOf(name));
      xs.splice(at < 0 ? xs.length : at, 0, name);
    }
    onchange(listToml(xs));
  }

  function set(name: string, to: string) {
    suggestionMessage = '';
    const pairs = (table ?? []).filter(([k]) => k !== name);
    const v = to.trim();
    if (v && !(mode === 'name' && v === name)) {
      const at = (table ?? []).findIndex(([k]) => k === name);
      pairs.splice(at < 0 ? pairs.length : at, 0, [name, v]);
    }
    onchange(tableToml(pairs));
  }

  const valueOf = (name: string) => table?.find(([k]) => k === name)?.[1] ?? '';
</script>

<section class="colmap" aria-label={t('pe.map.title')}>
  <div class="head">
    <h3>{t('pe.map.title')}</h3>
    {#if from}
      <button class="link" onclick={() => { suggestionMessage = ''; onread(); }} disabled={reading}>
        <RefreshCw size={14} strokeWidth={1.5} />
        {reading ? t('pe.map.reading') : t('pe.map.read', { name: from })}
      </button>
    {/if}
  </div>
  {#if !from}
    <p class="note">{t('pe.map.noInput')}</p>
  {:else if error}
    <p class="note bad mono">{error}</p>
  {:else if raw}
    <p class="note">{t('pe.map.raw')}</p>
  {:else if columns}
    <label class="search">{t('pe.map.search')}
      <input class="input" type="search" bind:value={query} />
    </label>
    {#if mode === 'keep' || mode === 'drop'}
      <div class="bulk">
        <button type="button" class="link" onclick={() => toggleVisible(true)} disabled={!visible.length}>{t('pe.map.selectVisible')}</button>
        <button type="button" class="link" onclick={() => toggleVisible(false)} disabled={!visible.length}>{t('pe.map.clearVisible')}</button>
      </div>
      <p class="note">{t('pe.map.bulkHint')}</p>
    {/if}
    {#if !visible.length}<p class="note" role="status">{t('pe.map.noMatches')}</p>{/if}
    <table>
      <thead>
        <tr>
          <th>{t('pe.map.column')}</th>
          <th>{mode === 'keep' ? t('pe.map.keep') : mode === 'drop' ? t('pe.map.drop') : mode === 'name' ? t('pe.map.newName') : t('pe.map.type')}</th>
        </tr>
      </thead>
      <tbody>
        {#each visible as c (c.name)}
          <tr>
            <td>
              <span class="name">{c.name}</span>
              <span class="mono muted small">{c.type}</span>
            </td>
            <td>
              {#if mode === 'keep' || mode === 'drop'}
                <input
                  type="checkbox"
                  aria-label="{mode === 'keep' ? t('pe.map.keep') : t('pe.map.drop')}: {c.name}"
                  checked={list?.includes(c.name)}
                  onchange={(e) => toggle(c.name, (e.currentTarget as HTMLInputElement).checked)}
                />
              {:else}
                <input
                  class="input"
                  class:mono={mode === 'type'}
                  aria-label="{mode === 'name' ? t('pe.map.newName') : t('pe.map.type')}: {c.name}"
                  list={mode === 'type' ? 'cast-types' : undefined}
                  placeholder={t('pe.map.unchanged')}
                  value={valueOf(c.name)}
                  onchange={(e) => set(c.name, (e.currentTarget as HTMLInputElement).value)}
                />
              {/if}
            </td>
          </tr>
        {/each}
        {#each missing as name (name)}
          <tr class="gone">
            <td><span class="name">{name}</span> <span class="neg small">{t('pe.map.missing')}</span></td>
            <td>
              <button class="link" onclick={() => (list ? toggle(name, false) : set(name, ''))}>{t('pe.map.forget')}</button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
    {#if mode === 'keep' && list && list.length}
      <div class="order">
        <h4>{t('pe.map.order')}</h4>
        <p class="note">{t('pe.map.orderHint')}</p>
        <ol bind:this={orderList} aria-label={t('pe.map.order')}>
          {#each list as name, index (index)}
            <li draggable="true" ondragstart={(event) => { dragging = index; event.dataTransfer?.setData('text/plain', name); }}
              ondragend={() => (dragging = null)} ondragover={(event) => { if (dragging !== null) event.preventDefault(); }}
              ondrop={(event) => { event.preventDefault(); if (dragging !== null) move(dragging, index); dragging = null; }}>
              <span class="order-name">{name}</span>
              <button type="button" class="link" data-direction="up" aria-label="{t('pe.map.moveUp')}: {name}" disabled={index === 0} onclick={() => move(index, index - 1, 'up')}>↑</button>
              <button type="button" class="link" data-direction="down" aria-label="{t('pe.map.moveDown')}: {name}" disabled={index === list.length - 1} onclick={() => move(index, index + 1, 'down')}>↓</button>
            </li>
          {/each}
        </ol>
      </div>
    {/if}
    {#if mode === 'name'}
      <details class="suggest">
        <summary>{t('pe.suggest.title')}</summary>
        <p class="note">{t('pe.suggest.hint')}</p>
        <label>{t('pe.suggest.targets')}
          <textarea class="input mono" rows="4" bind:value={targets} oninput={() => (suggestionMessage = '')}></textarea>
        </label>
        <button class="link" onclick={suggest} disabled={!targets}>{t('pe.suggest.suggest')}</button>
        {#if suggestionMessage}<p class="note" role="status">{suggestionMessage}</p>{/if}
      </details>
    {/if}
    <datalist id="cast-types">
      {#each CAST_TYPES as ty (ty)}<option value={ty}></option>{/each}
    </datalist>
  {:else}
    <p class="note">{t('pe.map.hint')}</p>
  {/if}
</section>

<style>
  .colmap {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border: 1px solid var(--line);
    border-radius: var(--r-control);
    background: var(--raised);
  }
  .search { display: grid; gap: 4px; font-size: .8125rem; }
  .bulk { display: flex; flex-wrap: wrap; gap: 12px; }
  .order { border: 1px solid var(--line); border-radius: var(--r-control); padding: 8px; }
  .order h4 { margin: 0 0 4px; font-size: .8125rem; }
  .order ol { margin: 8px 0 0; padding-left: 2em; }
  .order li { padding: 3px 0; cursor: grab; }
  .order-name { display: inline-block; min-width: 8em; overflow-wrap: anywhere; }
  .order button { margin-left: 8px; }
  .suggest { border: 1px solid var(--line); border-radius: var(--r-control); padding: 8px; }
  .suggest summary { cursor: pointer; font-size: .8125rem; font-weight: 600; }
  .suggest label { display: grid; gap: 4px; font-size: .8125rem; }
  .suggest textarea { width: 100%; min-height: 5em; }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  h3 {
    margin: 0;
    font-size: 0.8125rem;
    font-weight: 600;
  }
  .link {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    font: inherit;
    font-size: 0.8125rem;
    cursor: pointer;
  }
  .link[disabled] {
    color: var(--muted);
    cursor: default;
  }
  .note {
    margin: 0;
    font-size: 0.8125rem;
    color: var(--muted);
  }
  .note.bad,
  .neg {
    color: var(--negative);
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.8125rem;
  }
  th {
    text-align: left;
    font-weight: 500;
    color: var(--muted);
    padding: 0 4px 4px;
  }
  td {
    padding: 4px;
    border-top: 1px solid var(--line);
    vertical-align: middle;
  }
  td:first-child {
    width: 50%;
    overflow-wrap: anywhere;
  }
  .name {
    margin-right: 4px;
  }
  .muted {
    color: var(--muted);
  }
  .small {
    font-size: 0.75rem;
  }
  td .input {
    width: 100%;
    height: 30px;
  }
  .gone .name {
    text-decoration: line-through;
  }
</style>
