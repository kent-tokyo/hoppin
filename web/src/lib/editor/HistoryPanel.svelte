<script lang="ts">
  import type { RunEntry, RunList } from '../pipeline';
  import { CircleCheck, FileDown, RefreshCw, RotateCcw, Square, TriangleAlert, X } from '@lucide/svelte';
  import { i18n } from '../i18n.svelte';
  import { rejectedUrl, runsExportUrl } from '../pipeline';

  let {
    runs,
    runStore,
    running,
    loadRuns,
    openRun,
    again,
    when,
    seconds,
    onclose,
  }: {
    runs: RunEntry[];
    runStore: RunList['store'];
    running: boolean;
    loadRuns: () => unknown;
    openRun: (e: RunEntry) => unknown;
    again: (e: RunEntry) => unknown;
    when: (ms: number) => string;
    seconds: (ms: number) => string;
    onclose: () => void;
  } = $props();

  const t = i18n.t;
</script>

<section class="preview history" aria-label={t('pe.history.title')}>
  <header>
    <h2>{t('pe.history.title')}</h2>
    <span class="muted small" title={runStore?.path ?? ''}>
      {#if !runStore}{t('pe.history.hint')}{:else if runStore.keep_days}{t('pe.history.kept', {
          days: i18n.number(runStore.keep_days),
          path: runStore.path,
        })}{:else}{t('pe.history.keptAll', { path: runStore.path })}{/if}
    </span>
    <span class="spacer"></span>
    {#if runs.length}
      <a class="link" href={runsExportUrl('csv')} download title={t('pe.history.exportHint')}>
        <FileDown size={14} strokeWidth={1.5} />{t('pe.history.exportCsv')}
      </a>
      <a class="link" href={runsExportUrl('json')} download title={t('pe.history.exportHint')}>
        <FileDown size={14} strokeWidth={1.5} />JSON
      </a>
    {/if}
    <button class="icon" title={t('pe.preview.refresh')} aria-label={t('pe.preview.refresh')} onclick={loadRuns}>
      <RefreshCw size={16} strokeWidth={1.5} />
    </button>
    <button class="icon" title={t('pe.close')} aria-label={t('pe.close')} onclick={onclose}>
      <X size={16} strokeWidth={1.5} />
    </button>
  </header>
  <div class="rows">
    {#if runs.length}
      <table class="data">
        <thead>
          <tr>
            <th scope="col">{t('pe.history.state')}</th>
            <th scope="col">{t('pe.history.started')}</th>
            <th scope="col">{t('pe.history.pipeline')}</th>
            <th scope="col" class="num">{t('pe.history.read')}</th>
            <th scope="col" class="num">{t('pe.history.written')}</th>
            <th scope="col" class="num">{t('pe.history.rejected')}</th>
            <th scope="col" class="num">{t('pe.history.time')}</th>
            <th scope="col"></th>
          </tr>
        </thead>
        <tbody>
          {#each runs as e (e.id)}
            <tr>
              <td>
                <span class="state" data-state={!e.done ? 'running' : e.ok ? 'ok' : e.state === 'cancelled' ? 'cancelled' : 'bad'}>
                  {#if !e.done}{t('pe.running')}{:else if e.ok}<CircleCheck size={14} strokeWidth={1.5} />{t(
                      'pe.history.ok',
                    )}{:else if e.state === 'awaiting-review'}<a href="#/approvals">{t('quality.waiting')}</a>{:else if e.state === 'cancelled'}<Square size={14} strokeWidth={1.5} />{t('pe.state.cancelled')}{:else if e.state === 'partial'}<TriangleAlert
                      size={14}
                      strokeWidth={1.5}
                    />{t('pe.state.partial')}{:else if e.state === 'rolled-back'}<TriangleAlert size={14} strokeWidth={1.5} />{t(
                      'pe.state.rolledBack',
                    )}{:else}<TriangleAlert size={14} strokeWidth={1.5} />{t('pe.history.failed')}{/if}
                </span>
                {#if e.recovered_by}<span class="muted small recovered">{t('pe.state.recovered', { id: e.recovered_by })}</span>{/if}
              </td>
              <td class="mono">{when(e.started_at)}</td>
              <td class="what" title={e.problem?.message ?? ''}>
                {e.name || t(e.kind === 'workflow' ? 'pe.untitledWf' : 'pe.untitled')}
                <span class="muted small mono" title={e.version}>{t('pe.history.version', { v: e.version.slice(0, 7) })}</span>
                {#if e.again_of}<span class="muted small">{t('pe.history.againOf', { id: e.again_of })}</span>{/if}
                {#if e.trigger}<span class="muted small">{t('pe.history.scheduled', { name: e.trigger })}</span>{/if}
                {#if e.started_by}<span class="muted small">{t('pe.history.by', { name: e.started_by })}</span>{/if}
                {#if e.problem}<span class="neg small mono">{e.problem.message}</span>{/if}
                {#if e.state === 'partial' && e.output_states.length}
                  <span class="small out-line">
                    {#each e.output_states as o, i (o.name)}{i ? ' · ' : ''}{o.name}: <span data-state={o.state}>{t(`pe.out.${o.state}`)}</span>{/each}
                  </span>
                {/if}
              </td>
              <td class="num mono">{e.done && e.ok ? i18n.number(e.read) : ''}</td>
              <td class="num mono">{e.done && e.ok ? i18n.number(e.written) : ''}</td>
              <td class="num mono" class:neg={e.rejected > 0}>{e.done && e.rejected ? i18n.number(e.rejected) : ''}</td>
              <td class="num mono">{seconds(e.millis)} s</td>
              <td class="acts">
                <button class="link" onclick={() => openRun(e)}>{t('pe.history.open')}</button>
                {#if e.rejected > 0}
                  <a class="link" href={rejectedUrl(e.id)} download="rejected-{e.id}.csv" title={t('pe.rejectedDownload')}>
                    <FileDown size={14} strokeWidth={1.5} />{t('pe.history.rejectedFile')}
                  </a>
                {/if}
                <button class="link" onclick={() => again(e)} disabled={running || !e.done}>
                  <RotateCcw size={14} strokeWidth={1.5} />{t('pe.history.again')}
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {:else}
      <p class="note">{t('pe.history.empty')}</p>
    {/if}
  </div>
</section>
