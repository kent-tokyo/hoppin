<script lang="ts">
  import { i18n } from './i18n.svelte';
  import { listToml, plainString, stringList, stringTable, tableToml } from './pipeline';
  interface Props { type: 'join' | 'lookup'; name: string; fields: Record<string, string>; mainColumns?: string[]; refColumns?: string[]; onchange: (fields: Record<string, string>) => void; }
  let { type, name, fields, mainColumns = [], refColumns = [], onchange }: Props = $props();
  const t = i18n.t;
  let keyLeft = $state(''); let keyRight = $state('');
  let valueFrom = $state(''); let valueTo = $state(''); let error = $state('');
  const left = $derived(stringList(fields.keys ?? ''));
  const right = $derived(stringList(fields['right-keys'] ?? ''));
  const how = $derived(plainString(fields.how ?? '') ?? 'inner');
  const keys = $derived(type === 'join'
    ? left && right && (!right.length || right.length === left.length)
      ? left.map((v, i): [string, string] => [v, right[i] ?? v]) : null
    : pairs(fields.keys ?? ''));
  const values = $derived(type === 'lookup' ? pairs(fields.values ?? '') : []);
  function pairs(raw: string): [string, string][] | null {
    const table = stringTable(raw); if (table) return table;
    const list = stringList(raw); return list ? list.map((item) => [item, item]) : null;
  }
  function add(kind: 'keys' | 'values', first: string, second: string) {
    const items = kind === 'keys' ? keys : values;
    const a = first.trim(), b = second.trim();
    if (!items || !a || !b || items.some(([x]) => x === a)) { error = t('pe.join.invalid'); return; }
    error = ''; write(kind, [...items, [a, b]]);
    if (kind === 'keys') { keyLeft = ''; keyRight = ''; } else { valueFrom = ''; valueTo = ''; }
  }
  function write(kind: 'keys' | 'values', items: [string, string][]) {
    if (type === 'join' && kind === 'keys') {
      onchange({ keys: listToml(items.map(([a]) => a)), 'right-keys': items.every(([a, b]) => a === b) ? '' : listToml(items.map(([, b]) => b)) });
    } else onchange({ [kind]: tableToml(items) });
  }
</script>
<section class="joinmap" aria-label="{t('pe.join.title')}: {name}">
  <h3>{t('pe.join.title')}: {name}</h3>
  <p class="note">{type === 'join' ? t('pe.join.joinHint') : t('pe.join.lookupHint')}</p>
  {#if type === 'join' && how.toLowerCase() === 'cross'}
    <p class="note">{t('pe.join.cross')}</p>
  {:else if keys === null || values === null}
    <p class="note">{t('pe.map.raw')}</p>
  {:else}
    <h4>{t('pe.join.keys')}</h4>
    <table><thead><tr><th>{t('pe.join.main')}</th><th>{t('pe.join.reference')}</th><th></th></tr></thead><tbody>
      {#each keys as [a, b], i (i)}
        <tr><td>{a}</td><td>{b}</td><td><button class="link" aria-label="{t('pe.map.forget')}: {a}" onclick={() => write('keys', keys.filter((_, n) => n !== i))}>{t('pe.map.forget')}</button></td></tr>
      {/each}
      <tr><td><input class="input" list="join-main-{name}" aria-label={t('pe.join.main')} bind:value={keyLeft} /></td><td><input class="input" list="join-ref-{name}" aria-label={t('pe.join.reference')} bind:value={keyRight} /></td><td><button class="link" onclick={() => add('keys', keyLeft, keyRight)}>{t('pe.expr.add')}</button></td></tr>
    </tbody></table>
    {#if type === 'lookup'}
      <h4>{t('pe.join.values')}</h4>
      <table><thead><tr><th>{t('pe.join.referenceValue')}</th><th>{t('pe.join.output')}</th><th></th></tr></thead><tbody>
        {#each values as [a, b], i (i)}
          <tr><td>{a}</td><td>{b}</td><td><button class="link" aria-label="{t('pe.map.forget')}: {a}" onclick={() => write('values', values.filter((_, n) => n !== i))}>{t('pe.map.forget')}</button></td></tr>
        {/each}
        <tr><td><input class="input" list="join-ref-{name}" aria-label={t('pe.join.referenceValue')} bind:value={valueFrom} /></td><td><input class="input" aria-label={t('pe.join.output')} bind:value={valueTo} /></td><td><button class="link" onclick={() => add('values', valueFrom, valueTo)}>{t('pe.expr.add')}</button></td></tr>
      </tbody></table>
    {/if}
    <datalist id="join-main-{name}">{#each mainColumns as c (c)}<option value={c}></option>{/each}</datalist>
    <datalist id="join-ref-{name}">{#each refColumns as c (c)}<option value={c}></option>{/each}</datalist>
    {#if error}<p class="bad" role="alert">{error}</p>{/if}
  {/if}
</section>
<style>
  .joinmap { display: flex; flex-direction: column; gap: 8px; padding: 12px; border: 1px solid var(--line); border-radius: var(--r-control); background: var(--raised); }
  h3, h4, p { margin: 0; font-size: .8125rem; }
  .note { color: var(--muted); } .bad { color: var(--negative); }
  table { width: 100%; border-collapse: collapse; font-size: .8125rem; }
  th { text-align: left; color: var(--muted); font-weight: 500; }
  td, th { padding: 4px; border-bottom: 1px solid var(--line); }
  td .input { width: 100%; min-width: 60px; height: 30px; }
  .link { border: 0; background: none; padding: 0; color: var(--accent); text-align: left; cursor: pointer; }
</style>
