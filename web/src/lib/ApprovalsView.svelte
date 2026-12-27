<script lang="ts">
  import { onMount } from 'svelte';
  import QualityReviews from './QualityReviews.svelte';
  import { i18n } from './i18n.svelte';
  import { failure } from './editor/failure';
  import { definitionDiff } from './definitionDiff';
  import { approve, loadApprovals, reject, setFolders, showProposal, type Approvals, type Shown } from './approvals';

  let { me }: { me: string | null } = $props();

  const t = i18n.t;
  let data = $state<Approvals | null>(null);
  let folders = $state('');
  let shown = $state<Shown | null>(null);
  let picked = $state<number | null>(null);
  let problem = $state('');
  let note = $state('');
  let busy = $state(false);

  /** How many files are decided with `p`. */
  const together = (p: { batch: number | null }) =>
    p.batch === null ? 1 : (data?.proposals.filter((o) => o.batch === p.batch).length ?? 1);

  const when = (ms: number) => new Date(ms).toLocaleString(i18n.locale);
  /** The changed lines and a little around them; `null` marks a gap. */
  const lines = $derived.by(() => {
    if (!shown) return [];
    const all = definitionDiff(shown.current, shown.text) ?? [];
    const near = new Set<number>();
    all.forEach((l, i) => {
      if (l.kind !== 'same') for (let j = i - 2; j <= i + 2; j++) near.add(j);
    });
    return all.map((l, i) => (near.has(i) ? l : null)).filter((l, i, a) => l !== null || (i > 0 && a[i - 1] !== null));
  });

  async function load() {
    try {
      data = await loadApprovals();
      folders = data.folders.join('\n');
    } catch (e) {
      problem = failure(e);
    }
  }
  onMount(() => void load());

  async function pick(id: number) {
    picked = id;
    shown = null;
    problem = '';
    note = '';
    try {
      const s = await showProposal(id);
      if (picked === id) shown = s;
    } catch (e) {
      problem = failure(e);
    }
  }

  async function act(run: () => Promise<unknown>, done: string) {
    busy = true;
    problem = '';
    note = '';
    try {
      await run();
      note = done;
      shown = null;
      picked = null;
      await load();
    } catch (e) {
      problem = failure(e);
    } finally {
      busy = false;
    }
  }

  const save = () => act(() => setFolders(folders.split('\n')), t('approval.foldersSaved'));
</script>

<section class="approvals" aria-labelledby="approvals-title">
  <h1 id="approvals-title">{t('approval.title')}</h1>
  <p class="muted">{t('approval.intro')}</p>
  {#if problem}<p class="bad" role="alert">{problem}</p>{/if}
  {#if note}<p role="status">{note}</p>{/if}
  {#if data && !data.on}
    <p class="caution">{t('approval.off')}</p>
  {:else if data}
    <form
      class="card"
      onsubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <label class="field">
        <span>{t('approval.folders')}</span>
        <textarea class="input mono" rows="3" bind:value={folders} spellcheck="false"></textarea>
      </label>
      <p class="muted small">{t('approval.foldersHint')}</p>
      <button class="btn" disabled={busy}>{t('approval.saveFolders')}</button>
    </form>

    <div class="card">
      <h2>{t('approval.changes')}</h2>
      <ul class="list">
        {#each data.proposals as p (p.id)}
          <li>
            <button class="pick" aria-pressed={picked === p.id} onclick={() => pick(p.id)}>
              <span class="mono">{p.path}</span>
              <span class="muted">{t(`approval.status.${p.status}`)} · {p.by} · {when(p.at)}{p.decided_by ? ` · ${p.decided_by}` : ''}{together(p) > 1 ? ` · ${t('approval.batch', { id: p.batch!, n: together(p) })}` : ''}</span>
            </button>
          </li>
        {:else}
          <li class="muted">{t('approval.none')}</li>
        {/each}
      </ul>
      {#if shown}
        <div class="shown" role="group" aria-label={shown.path}>
          {#if shown.stale && shown.status === 'open'}<p class="caution">{t('approval.stale')}</p>{/if}
          <pre>{#each lines as l, i (i)}{#if l}<span class={l.kind}>{l.kind === 'added' ? '+ ' : l.kind === 'removed' ? '- ' : '  '}{l.text}
</span>{:else}<span class="muted">  …
</span>{/if}{/each}</pre>
          {#if shown.status === 'open'}
            {#if shown.by === me}<p class="muted small">{t('approval.own')}</p>{/if}
            {#if together(shown) > 1}<p class="muted small">{t('approval.batchHint', { n: together(shown) })}</p>{/if}
            <div class="acts">
              <button class="btn primary" disabled={busy || shown.stale || shown.by === me} onclick={() => act(() => approve(shown!.id), t('approval.approved'))}>{together(shown) > 1 ? t('approval.approveAll', { n: together(shown) }) : t('approval.approve')}</button>
              <button class="btn" disabled={busy} onclick={() => act(() => reject(shown!.id), t('approval.rejected'))}>{together(shown) > 1 ? t('approval.rejectAll', { n: together(shown) }) : t('approval.reject')}</button>
            </div>
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</section>

<QualityReviews {me} />

<style>
  .approvals { display: flex; flex-direction: column; gap: 16px; }
  h1 { font-size: 20px; font-weight: 600; }
  h2 { font-size: 15px; font-weight: 600; }
  .card, .shown { display: grid; gap: 8px; justify-items: start; min-width: 0; }
  .card { border: 1px solid var(--line); border-radius: var(--r-card); padding: 16px; }
  .shown { width: 100%; }
  textarea { width: min(360px, 100%); }
  .list { margin: 0; padding: 0; list-style: none; width: 100%; max-height: 280px; overflow: auto; font-size: 13px; }
  .pick { display: grid; width: 100%; padding: 6px 8px; border: 0; border-radius: var(--r-control); background: none; color: var(--text); text-align: start; cursor: pointer; overflow-wrap: anywhere; }
  .pick:hover, .pick[aria-pressed='true'] { background: var(--raised); }
  .acts { display: flex; gap: 8px; }
  pre { width: 100%; max-height: 300px; overflow: auto; margin: 0; padding: 8px; border: 1px solid var(--line); border-radius: var(--r-control); font-size: 12px; }
  pre span { display: block; white-space: pre; }
  pre .added { color: var(--positive); }
  pre .removed { color: var(--negative); }
  .muted { color: var(--muted); }
  .bad { color: var(--negative); overflow-wrap: anywhere; }
  .caution { color: var(--caution); font-size: 13px; }
</style>
