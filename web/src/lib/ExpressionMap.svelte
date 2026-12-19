<script lang="ts">
  // A visual editor for the existing calc step's ordered expression table.
  import { i18n } from './i18n.svelte';
  import ExpressionHelpers from './ExpressionHelpers.svelte';
  import { columnExpression, stringTable, tableToml, type PreviewAnswer } from './pipeline';

  interface Props {
    value: string;
    from: string | null;
    columns: { name: string; type: string }[] | null;
    reading: boolean;
    error: string;
    preview: PreviewAnswer | null;
    previewing: boolean;
    stale: boolean;
    onread: () => void;
    onchange: (value: string) => void;
    onpreview: () => void;
  }
  let { value, from, columns, reading, error, preview, previewing, stale, onread, onchange, onpreview }: Props = $props();
  const t = i18n.t;
  const parsed = $derived(stringTable(value));
  const pairs = $derived(parsed && new Set(parsed.map(([name]) => name)).size === parsed.length ? parsed : null);
  const route = $derived(preview?.routes[0] ?? null);
  const conversions = ['to_text', 'to_number', 'to_integer', 'to_date', 'to_timestamp'];
  let name = $state('');
  let expression = $state('');
  let message = $state('');
  let live = $state(false);

  // Live preview is opt-in: it can read the input and runs the same safe
  // preview as the regular button. It never starts a full pipeline run.
  $effect(() => {
    const current = value;
    if (!live || !current.trim()) return;
    const timer = setTimeout(() => onpreview(), 700);
    return () => clearTimeout(timer);
  });

  function change(index: number, key: string, expr: string) {
    if (!pairs) return false;
    const trimmed = key.trim();
    if (!trimmed || pairs.some(([n], i) => i !== index && n === trimmed)) {
      message = t('pe.expr.duplicate');
      return false;
    }
    message = '';
    onchange(tableToml(pairs.map((pair, i) => i === index ? [trimmed, expr] : pair)));
    return true;
  }
  function add() {
    const key = name.trim();
    if (!pairs || !key || !expression.trim() || pairs.some(([n]) => n === key)) {
      message = t('pe.expr.duplicate');
      return;
    }
    onchange(tableToml([...pairs, [key, expression]]));
    name = '';
    expression = '';
    message = '';
  }
  function remove(index: number) {
    if (pairs) onchange(tableToml(pairs.filter((_, i) => i !== index)));
  }
  function drag(e: DragEvent, column: string) {
    e.dataTransfer?.setData('text/plain', columnExpression(column));
  }
  function dropped(e: DragEvent, previous: string): string | null {
    e.preventDefault();
    const text = e.dataTransfer?.getData('text/plain');
    if (!text) return null;
    const input = e.currentTarget as HTMLInputElement;
    const start = input.selectionStart ?? previous.length;
    const end = input.selectionEnd ?? start;
    return previous.slice(0, start) + text + previous.slice(end);
  }
</script>

<section class="exprmap" aria-label={t('pe.expr.title')}>
  <h3>{t('pe.expr.title')}</h3>
  <p class="note">{t('pe.expr.hint')}</p>
  {#if from}
    <button class="link" onclick={onread} disabled={reading}>
      {reading ? t('pe.map.reading') : t('pe.map.read', { name: from })}
    </button>
  {:else}
    <p class="note">{t('pe.map.noInput')}</p>
  {/if}
  {#if error}<p class="bad">{error}</p>{/if}
  {#if columns}
    <div class="inputs" aria-label={t('pe.expr.inputs')}>
      <span class="note">{t('pe.expr.inputs')}</span>
      {#each columns as column (column.name)}
        <button class="chip" draggable="true" ondragstart={(e) => drag(e, column.name)}
          onclick={() => (expression += columnExpression(column.name))} title={column.type}>
          {column.name} <span class="muted">{column.type}</span>
        </button>
      {/each}
    </div>
  {/if}
  {#if pairs === null}
    <p class="note">{t('pe.map.raw')}</p>
  {:else}
    <div class="scroll"><table>
      <thead><tr><th>{t('pe.expr.output')}</th><th>{t('pe.expr.expression')}</th><th>{t('pe.expr.type')}</th><th></th></tr></thead>
      <tbody>
        {#each pairs as [key, expr], index (key)}
          <tr>
            <td><input class="input" aria-label="{t('pe.expr.output')}: {key}" value={key}
              onchange={(e) => { if (!change(index, e.currentTarget.value, expr)) e.currentTarget.value = key; }} /></td>
            <td><input class="input mono" aria-label="{t('pe.expr.expression')}: {key}" value={expr}
              onchange={(e) => change(index, key, e.currentTarget.value)}
              ondragover={(e) => e.preventDefault()}
              ondrop={(e) => { const next = dropped(e, expr); if (next !== null) change(index, key, next); }} />
              <ExpressionHelpers name={key} expression={expr} onchange={(next) => change(index, key, next)} />
            </td>
            <td>
              <span class="note">{!stale ? (route?.columns.find((c) => c.name === key)?.type ?? '—') : '—'}</span>
              <select class="input" aria-label="{t('pe.expr.convert')}: {key}" value=""
                onchange={(e) => { const fn = e.currentTarget.value; if (fn) change(index, key, `${fn}(${expr})`); e.currentTarget.value = ''; }}>
                <option value="">{t('pe.expr.convert')}</option>
                {#each conversions as fn (fn)}<option value={fn}>{fn}</option>{/each}
              </select>
            </td>
            <td><button class="link" aria-label="{t('pe.map.forget')}: {key}" onclick={() => remove(index)}>{t('pe.map.forget')}</button></td>
          </tr>
        {/each}
        <tr>
          <td><input class="input" aria-label={t('pe.expr.newOutput')} bind:value={name} /></td>
          <td><input class="input mono" aria-label={t('pe.expr.newExpression')} bind:value={expression}
            ondragover={(e) => e.preventDefault()}
            ondrop={(e) => { const next = dropped(e, expression); if (next !== null) expression = next; }} /></td>
          <td></td>
          <td><button class="link" onclick={add}>{t('pe.expr.add')}</button></td>
        </tr>
      </tbody>
    </table></div>
    {#if message}<p class="bad" role="alert">{message}</p>{/if}
    <label class="live"><input type="checkbox" bind:checked={live} /> {t('pe.expr.live')}</label>
    {#if live}
      {#if previewing}<p class="note">{t('pe.preview.loading')}</p>
      {:else if preview?.problem}<p class="bad">{preview.problem.message}</p>
      {:else if route}
        {#if stale}<p class="note">{t('pe.preview.stale')}</p>{/if}
        <div class="scroll"><table class="preview-table"><thead><tr>
          {#each route.columns as c, i (i)}<th>{c.name}<span class="muted"> {c.type}</span></th>{/each}
        </tr></thead><tbody>
          {#each route.rows.slice(0, 5) as row, i (i)}<tr>{#each row as cell, j (j)}<td>{cell}</td>{/each}</tr>{/each}
        </tbody></table></div>
        {#if !route.rows.length}<p class="note">{t('pe.preview.none')}</p>{/if}
      {/if}
    {/if}
  {/if}
</section>

<style>
  .exprmap { display: flex; flex-direction: column; gap: 8px; padding: 12px; border: 1px solid var(--line); border-radius: var(--r-control); background: var(--raised); }
  h3, p { margin: 0; }
  h3 { font-size: .8125rem; }
  .note, .live, .link, table, .bad { font-size: .8125rem; }
  .note, .muted { color: var(--muted); }
  .bad { color: var(--negative); overflow-wrap: anywhere; }
  .link { border: 0; background: none; padding: 0; color: var(--accent); text-align: left; cursor: pointer; }
  .link:disabled { color: var(--muted); cursor: default; }
  .inputs { display: flex; flex-wrap: wrap; gap: 4px; align-items: center; }
  .chip { border: 1px solid var(--line); border-radius: var(--r-control); background: var(--raised); color: inherit; padding: 4px; cursor: grab; }
  .scroll { overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; }
  th { text-align: left; font-weight: 500; color: var(--muted); }
  td, th { padding: 4px; border-bottom: 1px solid var(--line); }
  td .input { width: 100%; min-width: 90px; height: 30px; }
  .preview-table td, .preview-table th { white-space: nowrap; }
</style>
