<script lang="ts">
  import { onMount } from 'svelte';
  import { Eye, FileDown } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { humanBytes, inspectFile } from './api';
  import { inspectExcel, DEFAULT_EXCEL, EXCEL_NAME } from './excel';
  import { failure } from './editor/failure';
  import { outputFiles, outputUrl, type OutputFile } from './outputs';

  let { id }: { id: number } = $props();

  const t = i18n.t;
  /** Rows of a table shown. */
  const ROWS = 20;
  /** Larger files are only downloaded. */
  const LIMIT = 10 * 1024 * 1024;
  const TABLE = /\.(csv|tsv|txt)$/i;
  const TEXT = /\.(json|jsonl|ndjson|xml)$/i;
  const viewable = (f: OutputFile) => f.bytes <= LIMIT && (TABLE.test(f.name) || TEXT.test(f.name) || EXCEL_NAME.test(f.name));

  type Shown = { index: number; headers: string[]; rows: string[][]; total: number } | { index: number; text: string };
  let files = $state<OutputFile[]>([]);
  let shown = $state<Shown | null>(null);
  let error = $state('');

  onMount(() => void outputFiles(id).then((f) => (files = f)).catch((e) => (error = failure(e))));

  async function view(f: OutputFile) {
    error = '';
    if (shown?.index === f.index) {
      shown = null;
      return;
    }
    try {
      const res = await fetch(outputUrl(id, f.index));
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const blob = await res.blob();
      if (TEXT.test(f.name)) {
        shown = { index: f.index, text: (await blob.text()).slice(0, 4000) };
        return;
      }
      const file = new File([blob], f.name);
      const p = EXCEL_NAME.test(f.name)
        ? await inspectExcel(file, { ...DEFAULT_EXCEL }, i18n.locale)
        : await inspectFile(file, { encoding: '', delimiter: '' }, i18n.locale);
      shown = { index: f.index, headers: p.headers, rows: p.sample.slice(0, ROWS).map((r) => r.fields), total: p.rows };
    } catch (e) {
      error = failure(e);
    }
  }
</script>

{#if files.length}
  <ul class="files">
    {#each files as f (f.index)}
      <li>
        <span class="mono name">{f.name}</span>
        <span class="muted">{f.step} · {humanBytes(f.bytes, i18n.locale)}</span>
        {#if viewable(f)}
          <button type="button" class="btn sm" aria-expanded={shown?.index === f.index} onclick={() => view(f)}><Eye size={14} strokeWidth={1.5} />{t('out.view')}</button>
        {/if}
        <a class="btn sm" href={outputUrl(id, f.index)} download={f.name}><FileDown size={14} strokeWidth={1.5} />{t('out.download')}</a>
      </li>
      {#if shown?.index === f.index}
        <li class="content">
          {#if 'text' in shown}
            <pre>{shown.text}</pre>
          {:else}
            <table>
              <thead><tr>{#each shown.headers as h, i (i)}<th scope="col">{h}</th>{/each}</tr></thead>
              <tbody>
                {#each shown.rows as r, i (i)}<tr>{#each r as v, j (j)}<td>{v}</td>{/each}</tr>{/each}
              </tbody>
            </table>
            <p class="muted">{t('out.rows', { shown: i18n.number(shown.rows.length), all: i18n.number(shown.total) })}</p>
          {/if}
        </li>
      {/if}
    {/each}
  </ul>
{/if}
{#if error}<p class="bad" role="alert">{error}</p>{/if}

<style>
  .files { list-style: none; margin: 6px 0 0; padding: 0; display: grid; gap: 6px; min-width: 0; }
  li { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .name { overflow-wrap: anywhere; }
  a.btn { text-decoration: none; }
  .content { display: block; max-height: 300px; overflow: auto; border: 1px solid var(--line); border-radius: var(--r-control); background: var(--card); color: var(--text); }
  table { border-collapse: collapse; min-width: 100%; font-size: 12px; }
  th, td { padding: 4px 10px; border-bottom: 1px solid var(--line); text-align: left; white-space: nowrap; }
  pre { margin: 0; padding: 8px 10px; font-size: 12px; white-space: pre-wrap; overflow-wrap: anywhere; }
  .content p { padding: 4px 10px; font-size: 12px; }
  .muted { color: var(--muted); }
  .bad { color: var(--negative); overflow-wrap: anywhere; }
</style>
