<script lang="ts">
  import { onMount } from 'svelte';
  import { i18n } from './i18n.svelte';
  import { failure } from './editor/failure';
  import { definitionDiff } from './definitionDiff';
  import { findingText } from './designCheck';
  import { loadLibrary } from './library';
  import { appliable, applyBundle, checkBundle, exportBundle, readBundle, type Bundle, type Planned } from './promote';

  const t = i18n.t;
  let paths = $state<string[]>([]);
  let chosen = $state<string[]>([]);
  let leftOut = $state<string[]>([]);
  let bundle = $state<Bundle | null>(null);
  let keep = $state(true);
  let plan = $state<Planned[] | null>(null);
  let confirming = $state(false);
  let written = $state<string[] | null>(null);
  let waiting = $state<string[]>([]);
  let problem = $state('');
  let busy = $state(false);
  let asked = 0;

  onMount(async () => {
    try {
      paths = (await loadLibrary()).files.filter((f) => f.format !== 'hop').map((f) => f.path);
    } catch (e) {
      problem = failure(e);
    }
  });

  async function save() {
    problem = '';
    leftOut = [];
    try {
      const out = await exportBundle($state.snapshot(chosen));
      leftOut = out.left_out;
      const link = document.createElement('a');
      link.href = URL.createObjectURL(new Blob([JSON.stringify(out.bundle, null, 2)], { type: 'application/json' }));
      link.download = 'hoppin-bundle.json';
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 1000);
    } catch (e) {
      problem = failure(e);
    }
  }

  async function check() {
    if (!bundle) return;
    const id = ++asked;
    plan = null;
    confirming = false;
    written = null;
    waiting = [];
    problem = '';
    try {
      const { files } = await checkBundle($state.snapshot(bundle), keep);
      if (id === asked) plan = files;
    } catch (e) {
      if (id === asked) problem = failure(e);
    }
  }

  async function open(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;
    plan = null;
    bundle = null;
    problem = '';
    try {
      bundle = readBundle(await file.text());
    } catch {
      problem = t('promote.notBundle');
      return;
    }
    await check();
  }

  async function apply() {
    if (!bundle || !plan) return;
    busy = true;
    problem = '';
    try {
      const base = Object.fromEntries(plan.map((p) => [p.path, p.base]));
      const done = await applyBundle($state.snapshot(bundle), keep, base);
      written = done.written;
      waiting = done.proposed;
      plan = null;
      bundle = null;
    } catch (e) {
      problem = failure(e);
    } finally {
      confirming = false;
      busy = false;
    }
  }

  /** The changed lines and a little around them; `null` marks a gap. */
  function lines(p: Planned) {
    const all = definitionDiff(p.current, p.text) ?? [];
    const near = new Set<number>();
    all.forEach((l, i) => {
      if (l.kind !== 'same') for (let j = i - 2; j <= i + 2; j++) near.add(j);
    });
    return all.map((l, i) => (near.has(i) ? l : null)).filter((l, i, a) => l !== null || (i > 0 && a[i - 1] !== null));
  }
</script>

<section class="promote" aria-labelledby="promote-title">
  <h1 id="promote-title">{t('promote.title')}</h1>
  <p class="muted">{t('promote.intro')}</p>
  {#if problem}<p class="bad" role="alert">{problem}</p>{/if}

  <div class="card">
    <h2>{t('promote.export')}</h2>
    {#if paths.length}
      <ul class="files">
        {#each paths as path (path)}
          <li><label><input type="checkbox" value={path} bind:group={chosen} /> <span class="mono">{path}</span></label></li>
        {/each}
      </ul>
    {:else}
      <p class="muted">{t('promote.noFiles')}</p>
    {/if}
    <button class="btn primary" disabled={!chosen.length} onclick={save}>{t('promote.download')}</button>
    {#each leftOut as why (why)}<p class="caution">{t('promote.leftOut', { why })}</p>{/each}
  </div>

  <div class="card">
    <h2>{t('promote.import')}</h2>
    <label class="field">
      <span>{t('promote.open')}</span>
      <input type="file" accept=".json,application/json" onchange={open} />
    </label>
    <label class="check"><input type="checkbox" bind:checked={keep} onchange={check} /> {t('promote.keep')}</label>
    {#if written}<p role="status">{t('promote.done', { n: i18n.number(written.length) })}</p>{/if}
    {#if waiting.length}<p class="caution" role="status">{t('promote.waiting', { names: waiting.join(', ') })}</p>{/if}
    {#if plan}
      {#each plan as p (p.path)}
        <div class="planned" role="group" aria-label={p.path}>
          <h3><span class="mono">{p.path}</span> <span class="tag">{t(`promote.status.${p.status}`)}</span></h3>
          {#if p.problem}<p class="bad">{p.problem}</p>{/if}
          {#if p.missing.length}<p class="caution">{t('promote.missing', { names: p.missing.join(', ') })}</p>{/if}
          {#each p.findings as f (f.code + f.message)}<p class="caution">{findingText(f)}</p>{/each}
          {#if p.status !== 'same' && !p.problem}
            <pre>{#each lines(p) as l, i (i)}{#if l}<span class={l.kind}>{l.kind === 'added' ? '+ ' : l.kind === 'removed' ? '- ' : '  '}{l.text}
</span>{:else}<span class="muted">  …
</span>{/if}{/each}</pre>
          {/if}
        </div>
      {/each}
      {#if confirming}
        <p role="alert">{t('promote.confirm')}</p>
        <div class="acts">
          <button class="btn primary" disabled={busy} onclick={apply}>{t('promote.apply')}</button>
          <button class="btn" onclick={() => (confirming = false)}>{t('lib.cancel')}</button>
        </div>
      {:else}
        <button class="btn primary" disabled={!appliable(plan)} onclick={() => (confirming = true)}>{t('promote.apply')}</button>
      {/if}
    {/if}
  </div>
</section>

<style>
  .promote { display: flex; flex-direction: column; gap: 16px; }
  h1 { font-size: 20px; font-weight: 600; }
  h2 { font-size: 15px; font-weight: 600; }
  h3 { font-size: 13px; font-weight: 500; }
  .card, .planned { display: grid; gap: 8px; justify-items: start; min-width: 0; }
  .card { border: 1px solid var(--line); border-radius: var(--r-card); padding: 16px; }
  .planned { width: 100%; border-top: 1px solid var(--line); padding-top: 8px; }
  .files { margin: 0; padding: 0; list-style: none; max-height: 240px; overflow: auto; overflow-wrap: anywhere; font-size: 13px; }
  .tag { margin-inline-start: 8px; padding: 1px 6px; border: 1px solid var(--line); border-radius: var(--r-control); font-size: 12px; }
  .acts { display: flex; gap: 8px; }
  .check { font-size: 13px; }
  input[type='file'] { max-width: 100%; }
  pre { width: 100%; max-height: 300px; overflow: auto; margin: 0; padding: 8px; border: 1px solid var(--line); border-radius: var(--r-control); font-size: 12px; }
  pre span { display: block; white-space: pre; }
  pre .added { color: var(--positive); }
  pre .removed { color: var(--negative); }
  .muted { color: var(--muted); }
  .bad { color: var(--negative); overflow-wrap: anywhere; }
  .caution { color: var(--caution, var(--negative)); overflow-wrap: anywhere; font-size: 13px; }
</style>
