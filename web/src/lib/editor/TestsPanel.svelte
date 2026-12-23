<script lang="ts">
  import type { UnitTests } from './unitTests.svelte';
  import type { TestFile } from '../pipeline';
  import { CircleCheck, FolderOpen, Play, RefreshCw, TriangleAlert, X } from '@lucide/svelte';
  import { i18n } from '../i18n.svelte';

  let {
    unit,
    openTested,
    onclose,
  }: {
    unit: UnitTests;
    openTested: (tf: TestFile) => unknown;
    onclose: () => void;
  } = $props();

  const t = i18n.t;
</script>

<section class="preview history find tests" aria-label={t('pe.tests.title')}>
  <header>
    <h2>{t('pe.tests.title')}</h2>
    <span class="muted small mono" title={unit.list?.folder ?? ''}>{unit.list?.folder ?? ''}</span>
    {#if unit.done.length}
      <span class="small" class:neg={unit.done.some((r) => !r.ok)}>
        {t('pe.tests.summary', {
          ok: i18n.number(unit.done.filter((r) => r.ok).length),
          bad: i18n.number(unit.done.filter((r) => !r.ok).length),
        })}
      </span>
    {/if}
    <span class="spacer"></span>
    <button class="btn" onclick={unit.runAll} disabled={unit.running || !unit.list?.tests.some((x) => !x.problem)}>
      <Play size={16} strokeWidth={1.5} />{t('pe.tests.runAll')}
    </button>
    <button class="icon" title={t('pe.tests.reload')} aria-label={t('pe.tests.reload')} onclick={unit.load}>
      <RefreshCw size={16} strokeWidth={1.5} />
    </button>
    <button class="icon" title={t('pe.close')} aria-label={t('pe.close')} onclick={onclose}>
      <X size={16} strokeWidth={1.5} />
    </button>
  </header>
  <div class="rows">
    {#if unit.error}<p class="note bad">{unit.error}</p>{/if}
    {#if unit.list?.tests.length}
      <table class="data">
        <thead>
          <tr>
            <th scope="col">{t('pe.tests.name')}</th>
            <th scope="col">{t('pe.tests.pipeline')}</th>
            <th scope="col">{t('pe.tests.result')}</th>
            <th scope="col"></th>
          </tr>
        </thead>
        <tbody>
          {#each unit.list.tests as tf (tf.path)}
            {@const r = unit.results[tf.path]}
            <tr>
              <td class="what">
                {tf.name}
                <span class="muted small mono">{tf.path}</span>
                {#if tf.problem}<span class="neg small mono">{tf.problem}</span>{/if}
              </td>
              <td class="what">
                {#if tf.pipeline_path}
                  <button class="link" onclick={() => openTested(tf)}>
                    <FolderOpen size={14} strokeWidth={1.5} /><span class="mono">{tf.pipeline}</span>
                  </button>
                {:else}<span class="mono">{tf.pipeline}</span>{/if}
              </td>
              <td class="what">
                {#if r === 'running'}
                  <span class="muted">{t('pe.tests.running')}</span>
                {:else if r?.ok}
                  <span class="pos test-mark"><CircleCheck size={14} strokeWidth={1.5} />{t('pe.tests.passed')}</span>
                  <span class="muted small mono">{t('pe.tests.ms', { n: i18n.number(r.elapsed_ms) })}</span>
                {:else if r}
                  <span class="neg test-mark"><TriangleAlert size={14} strokeWidth={1.5} />{t('pe.tests.failed', { n: i18n.number(r.failures.length) })}</span>
                  <ul class="failures">
                    {#each r.failures as f, i (i)}<li class="small mono">{f}</li>{/each}
                  </ul>
                  <span class="muted small mono">{t('pe.tests.ms', { n: i18n.number(r.elapsed_ms) })}</span>
                {/if}
              </td>
              <td class="acts">
                <button class="link" onclick={() => unit.runOne(tf.path)} disabled={!!tf.problem || r === 'running'}>
                  <Play size={14} strokeWidth={1.5} />{t('pe.tests.run')}
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {:else if unit.list}
      <p class="note">{t('pe.tests.empty')}</p>
    {/if}
  </div>
</section>
