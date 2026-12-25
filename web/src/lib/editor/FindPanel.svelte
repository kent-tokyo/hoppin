<script lang="ts">
  import type { Finder } from './finder.svelte';
  import type { FoundFile } from '../pipeline';
  import { FolderOpen, X } from '@lucide/svelte';
  import { i18n } from '../i18n.svelte';

  let {
    finder,
    openFound,
    when,
    onclose,
  }: {
    finder: Finder;
    openFound: (f: FoundFile) => unknown;
    when: (ms: number) => string;
    onclose: () => void;
  } = $props();

  const t = i18n.t;
</script>

<section class="preview history find" aria-label={t('pe.find.title')}>
  <header>
    <h2>{t('pe.find.title')}</h2>
    <input
      class="input find-q"
      type="search"
      bind:value={finder.query}
      oninput={() => finder.search()}
      placeholder={t('pe.find.placeholder')}
      aria-label={t('pe.find.placeholder')}
    />
    <span class="muted small mono" title={finder.found?.folder ?? ''}>{finder.found?.folder ?? ''}</span>
    <span class="spacer"></span>
    <button class="icon" title={t('pe.close')} aria-label={t('pe.close')} onclick={onclose}>
      <X size={16} strokeWidth={1.5} />
    </button>
  </header>
  <div class="rows">
    {#if finder.error}<p class="note bad">{finder.error}</p>{/if}
    {#if finder.found?.files.length}
      <table class="data">
        <thead>
          <tr>
            <th scope="col">{t('pe.find.name')}</th>
            <th scope="col">{t('pe.find.steps')}</th>
            <th scope="col">{t('pe.find.modified')}</th>
            <th scope="col"></th>
          </tr>
        </thead>
        <tbody>
          {#each finder.found.files as f (f.path)}
            <tr>
              <td class="what" title={f.description}>
                {f.name}
                {#each f.tags as g (g)}<span class="badge secondary">{g}</span>{/each}
                <span class="muted small mono">{f.path}</span>
                {#if f.problem}<span class="neg small mono">{f.problem}</span>{/if}
              </td>
              <td class="what">
                <span class="muted small">{t(f.kind === 'workflow' ? 'pe.find.actionsN' : 'pe.find.stepsN', { n: i18n.number(f.steps.length) })}{f.format === 'hop' ? ` · ${t('pe.find.hop')}` : ''}</span>
                <span class="small">{f.steps.join(' · ')}</span>
              </td>
              <td class="mono">{when(f.modified)}</td>
              <td class="acts">
                <button class="link" onclick={() => openFound(f)}>
                  <FolderOpen size={14} strokeWidth={1.5} />{t('pe.history.open')}
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if finder.found.more}<p class="note">{t('pe.find.more', { n: i18n.number(finder.found.files.length) })}</p>{/if}
    {:else if finder.found}
      <p class="note">{finder.query.trim() ? t('pe.find.none') : t('pe.find.empty')}</p>
    {/if}
  </div>
</section>
