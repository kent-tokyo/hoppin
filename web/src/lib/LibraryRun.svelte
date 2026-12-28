<script lang="ts">
  import ReferenceUses from './ReferenceUses.svelte';
  import { onDestroy, onMount } from 'svelte';
  import { CircleCheck, FileDown, FolderOpen, Play, Square, TriangleAlert, X } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { openAllowed, runAllowed } from './access.svelte';
  import { cancelRun, plainString, rejectedUrl, runStatus, stepTypes, type RunStatus } from './pipeline';
  import { failure } from './editor/failure';
  import OutputFiles from './OutputFiles.svelte';
  import { tabTitle } from './tabTitle';

  /** Runs one saved file under its row of the library. */
  let { path, name, onopen, onclose, ondone }: { path: string; name: string; onopen: () => void; onclose: () => void; ondone: () => void } = $props();

  const t = i18n.t;
  let stage = $state<'loading' | 'ask' | 'running' | 'done'>('loading');
  let workflow = $state(false);
  let targets = $state<string[]>([]);
  let defaults = $state<[string, string][]>([]);
  let values = $state<Record<string, string>>({});
  let id = $state<number | null>(null);
  let status = $state<RunStatus | null>(null);
  let error = $state('');
  let timer: ReturnType<typeof setTimeout> | undefined;
  let gone = false;

  const answer = $derived(status?.answer ?? null);
  const read = $derived(answer?.read ?? Math.max(0, ...(status?.counts.map((c) => c.rows_out) ?? [])));

  onMount(async () => {
    try {
      const [file, types] = await Promise.all([openAllowed(path), stepTypes()]);
      const p = file.pipeline;
      workflow = p.kind === 'workflow';
      const outputs = new Set(types.filter((x) => x.role === 'output' && x.kind === 'pipeline').map((x) => x.type));
      targets = workflow
        ? []
        : p.steps.filter((s) => outputs.has(s.type)).map((s) => {
            const value = (key: string) => {
              const v = s.fields.find((f) => f.key === key)?.value ?? '';
              return plainString(v) ?? v.trim();
            };
            const to = value('file') || value('table') || value('topic');
            return to ? `${s.name} → ${to}` : s.name;
          });
      // Passwords stay with the environment or the editor.
      defaults = p.parameters.filter(([k]) => !k.endsWith('_PASSWORD'));
      values = Object.fromEntries(defaults);
      stage = 'ask';
    } catch (e) {
      error = failure(e);
      stage = 'ask';
    }
  });
  $effect(() => {
    if (stage === 'running' || stage === 'done') {
      document.title = tabTitle(name, stage === 'running', answer);
      return () => (document.title = 'Hoppin');
    }
  });
  onDestroy(() => {
    gone = true;
    clearTimeout(timer);
  });

  async function poll() {
    try {
      status = await runStatus(id!);
      error = '';
    } catch (e) {
      error = failure(e);
    }
    if (status?.done) {
      stage = 'done';
      ondone();
    } else if (!gone) timer = setTimeout(poll, 500);
  }

  async function run(e: SubmitEvent) {
    e.preventDefault();
    error = '';
    status = null;
    stage = 'running';
    try {
      // Only what was changed: the rest keeps its default.
      const given = defaults.filter(([k, v]) => values[k] !== v).map(([k]) => [k, values[k]] as [string, string]);
      id = (await runAllowed(path, given)).id;
      await poll();
    } catch (err) {
      error = failure(err);
      stage = 'ask';
    }
  }
</script>

<div class="run">
  {#if stage === 'ask'}
    <form onsubmit={run}>
      <p>{t(workflow ? 'lib.run.confirmWf' : 'pe.runConfirm')}</p>
      {#if targets.length}<ul class="mono targets">{#each targets as x (x)}<li>{x}</li>{/each}</ul>{/if}
      {#each defaults as [k] (k)}
        <label><span class="mono">{k}</span><input class="input" bind:value={values[k]} /></label>
      {/each}
      <div class="buttons">
        <button class="btn primary"><Play size={14} strokeWidth={1.5} />{t('pe.runNow')}</button>
        <button class="btn" type="button" onclick={onclose}>{t('lib.cancel')}</button>
      </div>
    </form>
  {:else if stage === 'running'}
    <p role="status">{t('pe.running')} · {t('lib.run.rows', { n: i18n.number(read) })}</p>
    <div class="buttons">
      <button class="btn" disabled={id === null} onclick={() => void cancelRun(id!).catch((e) => (error = failure(e)))}><Square size={14} strokeWidth={1.5} />{t('pe.cancel')}</button>
    </div>
  {:else if stage === 'done' && answer}
    <div class="result" role="status">
      {#if answer.cancelled}
        <p><Square size={16} strokeWidth={1.5} />{t(workflow ? 'pe.runCancelledWf' : 'pe.runCancelled')}</p>
      {:else if answer.state === 'awaiting-review'}
        <p>{t('quality.waiting')}</p><a class="btn" href="#/approvals">{t('quality.open')}</a>
      {:else if answer.problem}
        <p class="bad"><TriangleAlert size={16} strokeWidth={1.5} /><span><strong>{t('pe.runFailed')}</strong> <span class="mono">{answer.problem.message}</span></span></p>
        <button class="btn" onclick={onopen}><FolderOpen size={14} strokeWidth={1.5} />{t('lib.run.fix')}</button>
      {:else}
        <p class="ok">
          <CircleCheck size={16} strokeWidth={1.5} />
          {answer.actions
            ? t('pe.wf.done', { seconds: (answer.millis / 1000).toFixed(2), n: i18n.number(answer.actions.length) })
            : t('pe.runDone', { seconds: (answer.millis / 1000).toFixed(2), read: i18n.number(answer.read), written: i18n.number(answer.written) })}
          {#if answer.rejected}<span class="bad">{t('pe.rejected', { n: i18n.number(answer.rejected) })}</span>{/if}
        </p>
        {#if answer.rejected_rows}
          <a class="btn sm" href={rejectedUrl(id!)} download="rejected-{id}.csv"><FileDown size={14} strokeWidth={1.5} />{t('pe.rejectedDownload')}</a>
        {/if}
        <OutputFiles id={id!} />
      {/if}
      <button class="btn ghost sm close" aria-label={t('pe.close')} title={t('pe.close')} onclick={onclose}><X size={16} strokeWidth={1.5} /></button>
    </div>
  {/if}
  {#if answer}<ReferenceUses references={answer.references}/>{/if}
  {#if error}<p class="bad" role="alert">{error}</p>{/if}
</div>

<style>
  .run, form, .result { display: grid; gap: 8px; justify-items: start; min-width: 0; }
  .result { position: relative; justify-self: stretch; padding-right: 40px; }
  .close { position: absolute; top: 0; right: 0; }
  .buttons { display: flex; gap: 8px; }
  label { display: grid; grid-template-columns: minmax(120px, auto) minmax(0, 320px); align-items: center; gap: 8px; }
  .targets { margin: 0; padding-left: 20px; font-size: 12px; overflow-wrap: anywhere; }
  p { margin: 0; }
  p:has(:global(svg)) { display: flex; align-items: flex-start; gap: 6px; }
  p :global(svg) { flex: none; margin-top: 2px; }
  a.btn { text-decoration: none; }
  .bad { color: var(--negative); overflow-wrap: anywhere; }
  .ok :global(svg) { color: var(--positive, currentColor); }
</style>
