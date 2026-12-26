<script lang="ts">
  // Grouping columns and totals as rows to choose from.
  import { Plus, X } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { listToml } from './pipeline';
  import {
    AGGREGATES, aggregateName, completeAggregate, formatAggregates, needsColumn, parseGroupBy,
    type AggregateFn, type AggregateRow,
  } from './forms';

  interface Props {
    group: string;
    aggregates: string;
    columns: { name: string; type: string }[] | null;
    reading: boolean;
    onread: () => void;
    onchange: (values: { group: string; aggregates: string }) => void;
  }
  let { group, aggregates, columns, reading, onread, onchange }: Props = $props();
  const t = i18n.t;
  const LABEL: Record<AggregateFn, string> = {
    sum: 'pe.agg.sum', count: 'pe.agg.count', count_values: 'pe.agg.countValues',
    count_distinct: 'pe.agg.distinct', avg: 'pe.agg.avg', min: 'pe.agg.min', max: 'pe.agg.max',
    first: 'pe.agg.first', last: 'pe.agg.last', median: 'pe.agg.median', concat: 'pe.agg.concat',
  };

  let keys = $state<string[]>(['']);
  let rows = $state<AggregateRow[]>([]);
  /** Names typed by hand are kept when the function or column changes. */
  let auto = $state<boolean[]>([]);
  let raw = $state(false);
  let message = $state('');
  let written: string | null = null;
  const blank = (): AggregateRow => ({ name: '', fn: 'sum', column: '' });

  $effect.pre(() => {
    const now = JSON.stringify([group, aggregates]);
    if (now === written) return;
    written = now;
    const parsed = parseGroupBy(group, aggregates);
    raw = !parsed;
    keys = parsed?.group.length ? parsed.group : [''];
    rows = parsed?.aggregates.length ? parsed.aggregates : [blank()];
    auto = rows.map((r) => !r.name);
  });

  function write() {
    const complete = rows.filter(completeAggregate);
    if (new Set(complete.map((r) => r.name)).size !== complete.length) {
      message = t('pe.expr.duplicate');
      return;
    }
    message = '';
    const next = { group: listToml(keys.filter(Boolean)), aggregates: formatAggregates(rows) };
    written = JSON.stringify([next.group, next.aggregates]);
    onchange(next);
  }
  function rename(i: number) {
    const r = rows[i];
    if (!auto[i] || (needsColumn(r.fn) && !r.column)) return;
    r.name = aggregateName(r.fn, r.column, rows.filter((_, j) => j !== i).map((x) => x.name));
  }
  function update(i: number, change: Partial<AggregateRow>) {
    Object.assign(rows[i], change);
    rename(i);
    write();
  }
  function removeKey(i: number) {
    keys.splice(i, 1);
    if (!keys.length) keys.push('');
    write();
  }
  function removeRow(i: number) {
    rows.splice(i, 1);
    auto.splice(i, 1);
    if (!rows.length) { rows.push(blank()); auto.push(true); }
    write();
  }
  const read = () => { if (!columns && !reading) onread(); };
</script>

<section class="form" aria-label={t('pe.groupForm.title')}>
  <h3>{t('pe.groupForm.title')}</h3>
  {#if raw}
    <p class="muted small">{t('pe.form.raw')}</p>
  {:else}
    <p class="muted small">{t('pe.groupForm.by')}</p>
    {#each keys as key, i (i)}
      <div class="key">
        <input class="input mono" list="form-columns" aria-label={t('pe.groupForm.by')} placeholder={t('pe.cond.column')}
          value={key} onfocus={read} onchange={(e) => { keys[i] = e.currentTarget.value.trim(); write(); }} />
        <button type="button" class="icon" title={t('pe.form.remove')} aria-label={t('pe.form.remove')}
          disabled={keys.length === 1 && !key} onclick={() => removeKey(i)}><X size={14} strokeWidth={1.5} /></button>
      </div>
    {/each}
    <button type="button" class="link add" onclick={() => keys.push('')}><Plus size={13} strokeWidth={1.5} />{t('pe.groupForm.addColumn')}</button>
    <p class="muted small">{t('pe.groupForm.totals')}</p>
    {#each rows as row, i (i)}
      <div class="row" role="group">
        <select class="select" aria-label={t('pe.groupForm.fn')} value={row.fn}
          onchange={(e) => update(i, { fn: e.currentTarget.value as AggregateFn })}>
          {#each AGGREGATES as fn (fn)}<option value={fn}>{t(LABEL[fn])}</option>{/each}
        </select>
        {#if needsColumn(row.fn)}
          <input class="input mono" list="form-columns" aria-label={t('pe.cond.column')} placeholder={t('pe.cond.column')}
            value={row.column} onfocus={read} onchange={(e) => update(i, { column: e.currentTarget.value.trim() })} />
        {:else}<span></span>{/if}
        <button type="button" class="icon" title={t('pe.form.remove')} aria-label={t('pe.form.remove')}
          disabled={rows.length === 1 && !row.name && !row.column} onclick={() => removeRow(i)}><X size={14} strokeWidth={1.5} /></button>
        <input class="input mono name" aria-label={t('pe.groupForm.name')} placeholder={t('pe.groupForm.name')}
          value={row.name} onchange={(e) => { auto[i] = !e.currentTarget.value.trim(); row.name = e.currentTarget.value.trim(); rename(i); write(); }} />
      </div>
    {/each}
    <datalist id="form-columns">
      {#each columns ?? [] as c (c.name)}<option value={c.name}>{c.type}</option>{/each}
    </datalist>
    <button type="button" class="link add" onclick={() => { rows.push(blank()); auto.push(true); }}><Plus size={13} strokeWidth={1.5} />{t('pe.groupForm.addTotal')}</button>
    {#if message}<p class="err small">{message}</p>{/if}
  {/if}
</section>

<style>
  .form { display: grid; gap: 6px; margin-bottom: 4px; justify-items: start; }
  h3 { margin: 0; font-size: 12px; font-weight: 600; }
  p { margin: 0; }
  .key { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 4px; width: 100%; }
  .row { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) auto; gap: 4px; width: 100%; }
  .name { grid-column: 1 / 3; }
  .link { border: 0; background: none; padding: 0; color: var(--accent); font-size: 13px; cursor: pointer; }
  .icon { display: grid; place-items: center; min-width: 28px; border: 0; border-radius: var(--r-control); background: none; color: var(--muted); cursor: pointer; }
  .icon:hover:enabled { background: var(--raised); color: var(--text); }
  .icon:disabled { opacity: 0.35; cursor: default; }
  .add { display: inline-flex; align-items: center; gap: 4px; }
</style>
