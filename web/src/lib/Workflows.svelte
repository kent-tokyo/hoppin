<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { i18n } from './i18n.svelte';
  import {
    allowedFiles,
    allowedRuns,
    cancelAllowed,
    openAllowed,
    reason,
    runAllowed,
    type FileRun,
    type OpenedFile,
    type WorkflowFile,
  } from './access.svelte';
  import PipelineEditor from './PipelineEditor.svelte';

  import { COL, everything, folderTree, narrow, sorted, tagCounts, type ResultFilter } from './library';

  const t = i18n.t;
  let files = $state<WorkflowFile[] | null>(null);
  let runs = $state<FileRun[]>([]);
  let by = $state(everything());
  let order = $state<keyof typeof COL>('name');
  const shown = $derived(sorted(narrow(files ?? [], by), { col: COL[order], dir: order === 'name' ? 'asc' : 'desc' }, i18n.locale));
  const folders = $derived(folderTree(files ?? [], files ?? [], i18n.locale));
  const tags = $derived(tagCounts(files ?? [], [], i18n.locale));
  let error = $state('');
  let opened = $state<OpenedFile | null>(null);
  /** The file about to run, while its parameters are asked for. */
  let asking = $state<string | null>(null);
  let values = $state<Record<string, string>>({});
  let starting = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let gone = false;

  async function load() {
    clearTimeout(timer);
    try {
      [files, runs] = await Promise.all([allowedFiles(), allowedRuns()]);
    } catch (e) {
      error = reason(e);
    }
    // Follow runs that are going.
    if (!gone && runs.some((r) => !r.done)) timer = setTimeout(load, 1500);
  }
  onMount(load);
  onDestroy(() => {
    gone = true;
    clearTimeout(timer);
  });

  function ask(f: WorkflowFile) {
    asking = asking === f.path ? null : f.path;
    values = Object.fromEntries(f.parameters);
  }

  async function start(e: SubmitEvent, f: WorkflowFile) {
    e.preventDefault();
    error = '';
    starting = true;
    try {
      // Only what was changed: the rest keeps its default.
      const given = f.parameters.filter(([k, v]) => values[k] !== v).map(([k]) => [k, values[k]] as [string, string]);
      await runAllowed(f.path, given);
      asking = null;
      await load();
    } catch (err) {
      error = reason(err);
    } finally {
      starting = false;
    }
  }

  async function open(f: WorkflowFile) {
    error = '';
    try {
      opened = await openAllowed(f.path);
    } catch (e) {
      error = reason(e);
    }
  }

  async function stop(r: FileRun) {
    try {
      await cancelAllowed(r.id);
      await load();
    } catch (e) {
      error = reason(e);
    }
  }

  const when = (ms: number) =>
    new Intl.DateTimeFormat(i18n.locale, { dateStyle: 'short', timeStyle: 'medium' }).format(ms);

  function outcome(r: FileRun): string {
    if (!r.done) return t('pe.running');
    if (r.ok) return t('pe.history.ok');
    if (r.state === 'awaiting-review') return t('quality.waiting');
    if (r.state === 'cancelled') return t('pe.state.cancelled');
    if (r.state === 'partial') return t('pe.state.partial');
    return t('pe.history.failed');
  }
</script>

{#if opened}
  <PipelineEditor
    limited={opened}
    onclose={() => {
      opened = null;
      void load();
    }}
  />
{:else}
  <section class="page" aria-labelledby="wf-title">
    <h1 id="wf-title">{t('wf.title')}</h1>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    {#if files && !files.length}
      <p class="muted">{t('wf.none')}</p>
    {:else if files}
      <div class="tools">
        <input class="input" type="search" bind:value={by.query} placeholder={t('wf.search')} aria-label={t('wf.search')} />
        {#if folders.length}
          <select class="select" aria-label={t('lib.folders')} bind:value={by.folder}>
            <option value={null}>{t('lib.folders.all')}</option>
            {#each folders as d (d.path)}<option value={d.path}>{d.path}</option>{/each}
          </select>
        {/if}
        {#if tags.length}
          <select class="select" aria-label={t('lib.tags')} value={by.tags[0] ?? ''} onchange={(e) => (by.tags = e.currentTarget.value ? [e.currentTarget.value] : [])}>
            <option value="">{t('wf.tags.all')}</option>
            {#each tags as g (g.tag)}<option value={g.tag}>{g.tag}</option>{/each}
          </select>
        {/if}
        <select class="select" aria-label={t('lib.result')} bind:value={by.result}>
          <option value="">{t('lib.result.all')}</option>
          {#each ['ok', 'failed', 'cancelled', 'running', 'never'] satisfies ResultFilter[] as r (r)}<option value={r}>{t(`lib.result.${r}`)}</option>{/each}
        </select>
        <select class="select" aria-label={t('wf.sort')} bind:value={order}>
          <option value="name">{t('wf.sort.name')}</option>
          <option value="run">{t('wf.sort.run')}</option>
          <option value="modified">{t('wf.sort.modified')}</option>
        </select>
      </div>
      {#if !shown.length}<p class="muted">{t('pe.find.none')}</p>{/if}
      <ul class="files" hidden={!shown.length}>
        {#each shown as f (f.path)}
          <li>
            <div class="line">
              <div class="what">
                <strong>{f.name}</strong>
                <span class="badge">{t(f.kind === 'workflow' ? 'pe.workflow' : 'pe.pipeline')}</span>
                {#each f.tags as g (g)}<span class="badge secondary">{g}</span>{' '}{/each}
                <span class="mono muted small">{f.path}</span>
                {#if f.description}<p>{f.description}</p>{/if}
                {#if f.last_run}<p class="small">{t('lib.lastRun')}: {t(`lib.result.${f.last_run.result}`)} · {when(f.last_run.at)}</p>{/if}
                {#if f.problem}<p class="error small">{f.problem}</p>{/if}
              </div>
              <div class="acts">
                {#if f.can.view}
                  <button class="btn sm" onclick={() => open(f)}>{t(f.can.edit ? 'wf.edit' : 'wf.view')}</button>
                {/if}
                {#if f.can.run}
                  <button class="btn sm primary" aria-expanded={asking === f.path} onclick={() => ask(f)} disabled={f.running || !!f.problem}>
                    {t(f.running ? 'pe.running' : 'wf.run')}
                  </button>
                {/if}
              </div>
            </div>
            {#if asking === f.path}
              <form class="ask" onsubmit={(e) => start(e, f)} aria-label={t('wf.run')}>
                <p>{t('wf.confirm', { name: f.name })}</p>
                {#each f.parameters as [name] (name)}
                  <label><span class="mono">{name}</span><input class="input" bind:value={values[name]} /></label>
                {/each}
                <div class="acts">
                  <button class="btn sm primary" disabled={starting}>{t('wf.start')}</button>
                  <button class="btn sm" type="button" onclick={() => (asking = null)}>{t('wf.cancel')}</button>
                </div>
              </form>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}

    {#if runs.length}
      <h2>{t('wf.runs')}</h2>
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th scope="col">{t('pe.history.state')}</th>
              <th scope="col">{t('pe.history.started')}</th>
              <th scope="col">{t('pe.history.pipeline')}</th>
              <th scope="col">{t('wf.by')}</th>
              <th scope="col" class="num">{t('pe.history.read')}</th>
              <th scope="col" class="num">{t('pe.history.written')}</th>
              <th scope="col" class="num">{t('pe.history.rejected')}</th>
              <th scope="col" class="num">{t('pe.history.time')}</th>
              <th scope="col"></th>
            </tr>
          </thead>
          <tbody>
            {#each runs as r (r.id)}
              <tr>
                <td class:bad={r.done && !r.ok} class:ok={r.ok}>{outcome(r)}</td>
                <td class="mono">{when(r.started_at)}</td>
                <td>
                  {r.name || r.file} <span class="mono muted small">{r.file}</span>
                  {#if r.done && !r.ok && r.state !== 'cancelled' && r.state !== 'awaiting-review'}
                    <p class="small bad">{r.problem ?? t('wf.failedHidden')}</p>
                  {/if}
                </td>
                <td>{r.started_by ?? ''}</td>
                <td class="num mono">{r.done ? i18n.number(r.read) : ''}</td>
                <td class="num mono">{r.done ? i18n.number(r.written) : ''}</td>
                <td class="num mono">{r.rejected ? i18n.number(r.rejected) : ''}</td>
                <td class="num mono">{(r.millis / 1000).toFixed(1)} s</td>
                <td>{#if r.can_cancel}<button class="btn sm" onclick={() => stop(r)}>{t('pe.cancel')}</button>{/if}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </section>
{/if}

<style>
  .page { width: 100%; max-width: 1100px; margin: 0 auto; display: flex; flex-direction: column; gap: 16px; }
  h1, h2, p { margin: 0; }
  h1 { font-size: 20px; }
  h2 { font-size: 16px; margin-top: 16px; }
  .tools { display: flex; flex-wrap: wrap; gap: 8px; }
  .tools .input { flex: 1 1 240px; }
  .files[hidden] { display: none; }
  .files { list-style: none; margin: 0; padding: 0; border: 1px solid var(--line); border-radius: var(--r-card); background: var(--card); box-shadow: var(--shadow-sm); }
  .files li { padding: 12px 16px; }
  .files li + li { border-top: 1px solid var(--line); }
  .line { display: flex; gap: 16px; align-items: center; justify-content: space-between; flex-wrap: wrap; }
  .what { flex: 1; min-width: 240px; overflow-wrap: anywhere; }
  .what p { margin-top: 4px; color: var(--text-2); line-height: 1.5; }
  .acts { display: flex; gap: 8px; }
  .ask { margin-top: 12px; padding: 12px; border-radius: var(--r-control); background: var(--raised); display: flex; flex-direction: column; gap: 12px; }
  .ask label { display: grid; grid-template-columns: minmax(120px, max-content) minmax(0, 320px); gap: 12px; align-items: center; }
  .scroll { overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; font-size: 13px; }
  th, td { padding: 8px 12px; border-bottom: 1px solid var(--line); text-align: left; vertical-align: top; }
  th { color: var(--muted); font-weight: 500; white-space: nowrap; }
  .num { text-align: right; }
  .muted { color: var(--muted); }
  .small { font-size: 12px; }
  .what .error, .error, .bad { color: var(--negative); overflow-wrap: anywhere; }
  .ok { color: var(--positive); }
</style>
