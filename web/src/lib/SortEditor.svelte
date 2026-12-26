<script lang="ts">
  // Sort keys as rows: column, direction, letter case.
  import { Plus, X } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { formatSort, parseSort, type SortRow } from './forms';

  interface Props {
    value: string;
    columns: { name: string; type: string }[] | null;
    reading: boolean;
    onread: () => void;
    onchange: (value: string) => void;
  }
  let { value, columns, reading, onread, onchange }: Props = $props();
  const t = i18n.t;

  let rows = $state<SortRow[]>([]);
  let raw = $state(false);
  let written: string | null = null;
  const blank = (): SortRow => ({ column: '', desc: false, ignoreCase: false });

  $effect.pre(() => {
    if (value === written) return;
    written = value;
    const parsed = parseSort(value);
    raw = !parsed;
    rows = parsed?.length ? parsed : [blank()];
  });

  function write() {
    written = formatSort(rows);
    onchange(written);
  }
  function remove(index: number) {
    rows.splice(index, 1);
    if (!rows.length) rows.push(blank());
    write();
  }
</script>

<section class="form" aria-label={t('pe.sortForm.title')}>
  <h3>{t('pe.sortForm.title')}</h3>
  {#if raw}
    <p class="muted small">{t('pe.form.raw')}</p>
  {:else}
    {#each rows as row, i (i)}
      <div class="row" role="group">
        <input class="input mono" list="form-columns" aria-label={t('pe.cond.column')} placeholder={t('pe.cond.column')}
          value={row.column} onfocus={() => { if (!columns && !reading) onread(); }}
          onchange={(e) => { row.column = e.currentTarget.value.trim(); write(); }} />
        <select class="select" aria-label={t('pe.sortForm.direction')} value={row.desc ? 'desc' : 'asc'}
          onchange={(e) => { row.desc = e.currentTarget.value === 'desc'; write(); }}>
          <option value="asc">{t('pe.sortForm.asc')}</option>
          <option value="desc">{t('pe.sortForm.desc')}</option>
        </select>
        <button type="button" class="icon" title={t('pe.form.remove')} aria-label={t('pe.form.remove')}
          disabled={rows.length === 1 && !row.column} onclick={() => remove(i)}><X size={14} strokeWidth={1.5} /></button>
        <label class="check"><input type="checkbox" checked={row.ignoreCase}
          onchange={(e) => { row.ignoreCase = e.currentTarget.checked; write(); }} />{t('pe.sortForm.ignoreCase')}</label>
      </div>
    {/each}
    <datalist id="form-columns">
      {#each columns ?? [] as c (c.name)}<option value={c.name}>{c.type}</option>{/each}
    </datalist>
    <button type="button" class="link add" onclick={() => rows.push(blank())}><Plus size={13} strokeWidth={1.5} />{t('pe.form.add')}</button>
  {/if}
</section>

<style>
  .form { display: grid; gap: 6px; margin-bottom: 4px; justify-items: start; }
  h3 { margin: 0; font-size: 12px; font-weight: 600; }
  .row { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) auto; gap: 4px; width: 100%; }
  .check { grid-column: 1 / 4; display: flex; align-items: center; gap: 6px; font-size: 12px; }
  .link { border: 0; background: none; padding: 0; color: var(--accent); font-size: 13px; cursor: pointer; }
  .icon { display: grid; place-items: center; min-width: 28px; border: 0; border-radius: var(--r-control); background: none; color: var(--muted); cursor: pointer; }
  .icon:hover:enabled { background: var(--raised); color: var(--text); }
  .icon:disabled { opacity: 0.35; cursor: default; }
  .add { display: inline-flex; align-items: center; gap: 4px; }
</style>
