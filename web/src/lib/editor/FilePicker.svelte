<script lang="ts">
  import { onMount } from 'svelte';
  import { ArrowUp, File, Folder, X } from '@lucide/svelte';
  import { i18n } from '../i18n.svelte';
  import { browse, matchesAll, type Listing } from '../pipeline';
  import { failure } from './failure';

  let {
    folders,
    start,
    onpick,
    onclose,
  }: {
    /** Pick a folder rather than a file. */
    folders: boolean;
    /** The setting's current value: its folder is opened first. */
    start: string;
    onpick: (path: string) => void;
    onclose: () => void;
  } = $props();

  const t = i18n.t;
  let dialog: HTMLDialogElement;
  let listing = $state<Listing | null>(null);
  let query = $state('');
  let error = $state('');
  let request = 0;

  async function show(dir: string) {
    const id = ++request;
    try {
      const l = await browse(dir);
      if (id !== request) return;
      listing = l;
      query = '';
      error = '';
    } catch (e) {
      if (id !== request) return;
      // A value that names no folder here: start at the top.
      if (dir && !listing) await show('');
      else error = failure(e);
    }
  }

  const parent = (path: string) => path.split('/').slice(0, -1).join('/');

  onMount(() => {
    dialog.showModal();
    show(folders ? start : parent(start));
  });

  const shown = $derived(
    (listing?.entries ?? []).filter((e) => (!folders || e.dir) && matchesAll(query, e.name)),
  );
</script>

<!-- Keys pressed here must not reach the editor (Delete removes a step). -->
<dialog bind:this={dialog} aria-label={t(folders ? 'pick.folder' : 'pick.file')} {onclose} onkeydown={(e) => e.stopPropagation()}>
  <header>
    <h2>{t(folders ? 'pick.folder' : 'pick.file')}</h2>
    <button class="icon" aria-label={t('pe.close')} title={t('pe.close')} onclick={onclose}><X size={16} strokeWidth={1.5} /></button>
  </header>
  <p class="scope">{t('pick.scope')}</p>
  <div class="where">
    <button class="btn" disabled={!listing?.dir} onclick={() => show(parent(listing?.dir ?? ''))}>
      <ArrowUp size={16} strokeWidth={1.5} />{t('pick.up')}
    </button>
    <span class="mono path">{listing?.dir ? `${listing.dir}/` : ''}</span>
  </div>
  <input class="input" type="search" bind:value={query} placeholder={t('pick.filter')} aria-label={t('pick.filter')} />
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <ul>
    {#each shown as entry (entry.path)}
      <li>
        <button type="button" onclick={() => (entry.dir ? show(entry.path) : onpick(entry.path))}>
          {#if entry.dir}<Folder size={16} strokeWidth={1.5} />{:else}<File size={16} strokeWidth={1.5} />{/if}
          <span>{entry.name}{entry.dir ? '/' : ''}</span>
        </button>
      </li>
    {:else}
      {#if listing}<li class="scope">{t('pick.empty')}</li>{/if}
    {/each}
  </ul>
  {#if listing?.more}<p class="scope">{t('pick.more', { n: i18n.number(listing.entries.length) })}</p>{/if}
  {#if folders && listing}
    <footer><button class="btn primary" onclick={() => onpick(listing!.dir || '.')}>{t('pick.here')}</button></footer>
  {/if}
</dialog>

<style>
  dialog {
    width: min(480px, 92vw);
    max-height: 80vh;
    margin: auto;
    padding: 16px;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-card);
    background: var(--card);
    color: var(--text);
  }
  dialog[open] { display: flex; flex-direction: column; gap: 8px; }
  dialog::backdrop { background: rgb(0 0 0 / 0.4); }
  header, .where { display: flex; align-items: center; gap: 8px; }
  h2 { flex: 1; font-size: 15px; font-weight: 600; }
  .scope { font-size: 12px; color: var(--muted); }
  .path { font-size: 12px; overflow-wrap: anywhere; }
  .error { font-size: 13px; color: var(--negative); }
  .input { width: 100%; height: 36px; padding: 0 12px; border: 1px solid var(--line-strong); border-radius: var(--r-control); background: var(--card); color: var(--text); }
  .icon { display: inline-grid; place-items: center; width: 32px; height: 32px; border: 0; border-radius: var(--r-control); background: none; color: var(--text-2); cursor: pointer; }
  ul { flex: 1; min-height: 120px; overflow: auto; list-style: none; margin: 0; padding: 0; }
  li button { display: flex; align-items: center; gap: 8px; width: 100%; padding: 6px 8px; border: 0; border-radius: var(--r-control); background: none; color: var(--text); text-align: left; font-size: 13px; cursor: pointer; }
  li button:hover { background: var(--raised); }
  li button :global(svg) { flex: none; color: var(--muted); }
  li button span { overflow-wrap: anywhere; }
  footer { display: flex; justify-content: flex-end; }
</style>
