<script lang="ts">
  // The filter condition as rows to choose from. The expression field below
  // stays the source: rows are read from it and written back into it.
  import { Plus, X } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import {
    CONDITION_OPS, formatCondition, parseCondition, takesList, takesNoValue, typedLiteral,
    type ConditionOp, type ConditionRow,
  } from './condition';

  interface Props {
    step: string;
    value: string;
    columns: { name: string; type: string }[] | null;
    reading: boolean;
    onread: () => void;
    onchange: (expression: string) => void;
  }
  let { step, value, columns, reading, onread, onchange }: Props = $props();
  const t = i18n.t;

  const LABEL: Record<ConditionOp, string> = {
    '=': 'pe.cond.op.eq', '!=': 'pe.cond.op.ne', '<': 'pe.cond.op.lt', '<=': 'pe.cond.op.le',
    '>': 'pe.cond.op.gt', '>=': 'pe.cond.op.ge', contains: 'pe.cond.op.contains',
    'not contains': 'pe.cond.op.notContains', 'starts with': 'pe.cond.op.starts',
    'ends with': 'pe.cond.op.ends', 'not starts with': 'pe.cond.op.notStarts',
    'not ends with': 'pe.cond.op.notEnds', in: 'pe.cond.op.in', 'not in': 'pe.cond.op.notIn',
    'is null': 'pe.cond.op.null', 'is not null': 'pe.cond.op.notNull',
  };

  let rows = $state<ConditionRow[]>([]);
  let match = $state<'all' | 'any'>('all');
  let raw = $state(false);
  /** What was last written here, so that its echo does not reload the rows. */
  let written: string | null = null;

  const blank = (): ConditionRow => ({ column: '', op: '=', values: [] });

  $effect.pre(() => {
    if (value === written) return;
    written = value;
    const c = parseCondition(value);
    raw = !c;
    rows = c?.rows.length ? c.rows : [blank()];
    match = c?.match ?? 'all';
  });

  const typeOf = (column: string) => columns?.find((c) => c.name === column)?.type ?? '';
  const complete = (r: ConditionRow) => r.column !== '' && (takesNoValue(r.op) || r.values.length > 0);
  const shown = (r: ConditionRow) => r.values.map((v) => v.text).join(', ');

  function write() {
    const next = formatCondition({ match, rows: rows.filter(complete) });
    written = next;
    onchange(next);
  }
  function literals(text: string, op: ConditionOp, column: string) {
    if (takesNoValue(op) || text === '') return [];
    const parts = takesList(op) ? text.split(/[,、，]/).map((x) => x.trim()).filter(Boolean) : [text];
    return parts.map((x) => typedLiteral(x, op, typeOf(column)));
  }
  function setColumn(row: ConditionRow, column: string) {
    row.column = column.trim();
    write();
  }
  function setOp(row: ConditionRow, op: ConditionOp) {
    const text = takesList(row.op) && !takesList(op) ? (row.values[0]?.text ?? '') : shown(row);
    row.op = op;
    row.values = literals(text, op, row.column);
    write();
  }
  function setValue(row: ConditionRow, text: string) {
    row.values = literals(text, row.op, row.column);
    write();
  }
  function remove(index: number) {
    rows.splice(index, 1);
    if (!rows.length) rows.push(blank());
    write();
  }
</script>

<section class="conditions" aria-label={t('pe.cond.title')}>
  <h3>{t('pe.cond.title')}</h3>
  {#if raw}
    <p class="muted small">{t('pe.cond.raw')}</p>
  {:else}
    {#if rows.length > 1}
      <select class="select match" aria-label={t('pe.cond.title')} value={match} onchange={(e) => { match = e.currentTarget.value as 'all' | 'any'; write(); }}>
        <option value="all">{t('pe.cond.all')}</option>
        <option value="any">{t('pe.cond.any')}</option>
      </select>
    {/if}
    {#each rows as row, i (i)}
      <div class="row" role="group">
        <input class="input mono column" list="cond-columns" aria-label={t('pe.cond.column')} placeholder={t('pe.cond.column')}
          value={row.column} onfocus={() => { if (!columns && !reading) onread(); }}
          onchange={(e) => setColumn(row, e.currentTarget.value)} />
        <select class="select op" aria-label={t('pe.cond.op')} value={row.op} onchange={(e) => setOp(row, e.currentTarget.value as ConditionOp)}>
          {#each CONDITION_OPS as op (op)}<option value={op}>{t(LABEL[op])}</option>{/each}
        </select>
        {#if !takesNoValue(row.op)}
          <input class="input mono value" aria-label={t('pe.cond.value')} placeholder={t(takesList(row.op) ? 'pe.cond.values' : 'pe.cond.value')}
            value={shown(row)} onchange={(e) => setValue(row, e.currentTarget.value)} />
        {/if}
        <button type="button" class="icon" title={t('pe.cond.remove')} aria-label={t('pe.cond.remove')}
          disabled={rows.length === 1 && !row.column && !row.values.length} onclick={() => remove(i)}>
          <X size={14} strokeWidth={1.5} />
        </button>
      </div>
    {/each}
    <datalist id="cond-columns">
      {#each columns ?? [] as c (c.name)}<option value={c.name}>{c.type}</option>{/each}
    </datalist>
    <button type="button" class="link add" onclick={() => rows.push(blank())}>
      <Plus size={13} strokeWidth={1.5} />{t('pe.cond.add')}
    </button>
  {/if}
</section>

<style>
  .conditions { display: grid; gap: 6px; margin-bottom: 4px; justify-items: start; }
  h3 { margin: 0; font-size: 12px; font-weight: 600; }
  .row { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) auto; gap: 4px; width: 100%; }
  .row .value { grid-column: 1 / 3; grid-row: 2; }
  .row .icon { grid-column: 3; grid-row: 1; }
  .link { border: 0; background: none; padding: 0; color: var(--accent); font-size: 13px; cursor: pointer; }
  .icon { display: grid; place-items: center; min-width: 28px; border: 0; border-radius: var(--r-control); background: none; color: var(--muted); cursor: pointer; }
  .icon:hover:enabled { background: var(--raised); color: var(--text); }
  .icon:disabled { opacity: 0.35; cursor: default; }
  .add { display: inline-flex; align-items: center; gap: 4px; }
</style>
