<script lang="ts">
  import { onMount } from 'svelte';
  import { i18n } from './i18n.svelte';
  import { failure } from './editor/failure';
  import { definitionDiff } from './definitionDiff';
  import { compareVersion, loadVersions, restoreVersion, same, type Changes, type Compared, type Versions } from './versions';

  let { path, onclose, onrestored }: { path: string; onclose: () => void; onrestored: () => void } = $props();

  const t = i18n.t;
  let list = $state<Versions | null>(null);
  let picked = $state<number | null>(null);
  let compared = $state<Compared | null>(null);
  let against = $state<'before' | 'current'>('before');
  let confirming = $state(false);
  let problem = $state('');
  let busy = $state(false);

  const when = (ms: number) =>
    new Date(ms).toLocaleString(i18n.locale, { year: 'numeric', month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' });
  const changes = $derived<Changes | null>(compared ? (against === 'before' ? compared.since_before : compared.to_current) : null);
  /** Old on the left, new on the right. */
  const lines = $derived.by(() => {
    if (!compared) return null;
    const all = against === 'before' ? definitionDiff(compared.before, compared.text) : definitionDiff(compared.text, compared.current);
    if (!all) return [];
    // Only the changed lines and a little around them.
    const near = new Set<number>();
    all.forEach((l, i) => {
      if (l.kind !== 'same') for (let j = i - 2; j <= i + 2; j++) near.add(j);
    });
    return all.map((l, i) => (near.has(i) ? l : null)).filter((l, i, a) => l !== null || (i > 0 && a[i - 1] !== null));
  });

  async function load() {
    problem = '';
    try {
      list = await loadVersions(path);
    } catch (e) {
      problem = failure(e);
    }
  }
  onMount(() => void load());

  async function pick(id: number) {
    picked = id;
    compared = null;
    confirming = false;
    problem = '';
    try {
      const c = await compareVersion(id);
      if (picked === id) compared = c;
    } catch (e) {
      problem = failure(e);
    }
  }

  async function restore() {
    if (picked === null || !list) return;
    busy = true;
    problem = '';
    try {
      await restoreVersion(picked, list.current);
      picked = null;
      compared = null;
      confirming = false;
      await load();
      onrestored();
    } catch (e) {
      problem = failure(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="versions" role="group" aria-label={t('ver.title')}>
  <div class="head">
    <strong>{t('ver.title')}</strong>
    <button class="btn ghost sm" onclick={onclose}>{t('lib.cancel')}</button>
  </div>
  {#if problem}<p class="bad" role="alert">{problem}</p>{/if}
  {#if list && !list.kept}<p class="muted">{t('ver.off')}</p>{/if}
  {#if list?.kept}
    <div class="body">
      <ul class="list">
        {#each list.versions as v, i (v.id)}
          <li>
            <button class="pick" aria-pressed={picked === v.id} onclick={() => pick(v.id)}>
              <span>{when(v.at)}{i === 0 ? ` · ${t('ver.current')}` : ''}</span>
              <span class="muted">{t(`ver.how.${v.how}`)}{v.by ? ` · ${v.by}` : ''}</span>
            </button>
          </li>
        {/each}
      </ul>
      {#if compared && changes}
        <div class="shown">
          <div class="modes" role="group" aria-label={t('ver.compare')}>
            {#each ['before', 'current'] as const as m (m)}
              <button class="btn sm" aria-pressed={against === m} onclick={() => (against = m)}>{t(`ver.against.${m}`)}</button>
            {/each}
          </div>
          {#if against === 'before' && !compared.before}
            <p class="muted">{t('ver.first')}</p>
          {:else if same(changes)}
            <p class="muted">{t('ver.same')}</p>
          {:else}
            <ul class="what">
              {#each changes.added as s (s)}<li>{t('ver.added', { step: s })}</li>{/each}
              {#each changes.removed as s (s)}<li>{t('ver.removed', { step: s })}</li>{/each}
              {#each changes.changed as c (c.step)}<li>{t('ver.changed', { step: c.step, keys: c.keys.join(', ') })}</li>{/each}
              {#if changes.links}<li>{t('ver.links')}</li>{/if}
              {#if changes.parameters}<li>{t('ver.parameters')}</li>{/if}
              {#if changes.functions}<li>{t('ver.functions')}</li>{/if}
              {#if changes.about}<li>{t('ver.about')}</li>{/if}
            </ul>
          {/if}
          {#if lines?.length}
            <pre>{#each lines as l, i (i)}{#if l}<span class={l.kind}>{l.kind === 'added' ? '+ ' : l.kind === 'removed' ? '- ' : '  '}{l.text}
</span>{:else}<span class="muted">  …
</span>{/if}{/each}</pre>
          {/if}
          {#if list.versions[0]?.id !== picked}
            {#if confirming}
              <p role="alert">{t('ver.restore.confirm')}</p>
              <div class="modes">
                <button class="btn primary sm" disabled={busy} onclick={restore}>{t('ver.restore')}</button>
                <button class="btn sm" onclick={() => (confirming = false)}>{t('lib.cancel')}</button>
              </div>
            {:else}
              <button class="btn sm" onclick={() => (confirming = true)}>{t('ver.restore')}</button>
            {/if}
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .versions, .shown { display: grid; gap: 8px; justify-items: start; min-width: 0; }
  .head { display: flex; gap: 8px; align-items: center; }
  .body { display: grid; grid-template-columns: minmax(200px, 260px) minmax(0, 1fr); gap: 16px; width: 100%; }
  .list { margin: 0; padding: 0; list-style: none; max-height: 360px; overflow: auto; }
  .pick { display: grid; width: 100%; padding: 6px 8px; border: 0; border-radius: var(--r-control); background: none; color: var(--text); text-align: start; font-size: 13px; cursor: pointer; }
  .pick:hover, .pick[aria-pressed='true'] { background: var(--raised); }
  .modes { display: flex; gap: 4px; }
  .modes [aria-pressed='true'] { background: var(--raised); border-color: var(--text); }
  .what { margin: 0; padding-left: 18px; font-size: 13px; }
  pre { width: 100%; max-height: 300px; overflow: auto; margin: 0; padding: 8px; border: 1px solid var(--line); border-radius: var(--r-control); font-size: 12px; }
  pre span { display: block; white-space: pre; }
  pre .added { color: var(--positive); }
  pre .removed { color: var(--negative); }
  .muted { color: var(--muted); }
  .bad { color: var(--negative); overflow-wrap: anywhere; }
  @media (max-width: 700px) {
    .body { grid-template-columns: minmax(0, 1fr); }
  }
</style>
