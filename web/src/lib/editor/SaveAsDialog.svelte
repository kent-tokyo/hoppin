<script lang="ts">
  // Saving under a new name, in the folder `hoppin serve` runs in.
  import { onMount } from 'svelte';
  import { i18n } from '../i18n.svelte';
  import { ApiError } from '../api';
  import { browse } from '../pipeline';
  import { failure } from './failure';

  const {
    initial,
    onsave,
    onclose,
  }: {
    initial: string;
    /** Writes the file; throws when it was not written. */
    onsave: (path: string) => Promise<void>;
    onclose: () => void;
  } = $props();

  const t = i18n.t;
  let dialog: HTMLDialogElement;
  // What was typed is kept; the first value is only where it starts.
  // svelte-ignore state_referenced_locally
  let path = $state(initial);
  let folders = $state<string[]>([]);
  let error = $state('');
  let busy = $state(false);

  onMount(() => {
    dialog.showModal();
    browse('')
      .then((l) => (folders = l.entries.filter((e) => e.dir).map((e) => `${e.path}/`)))
      .catch(() => {});
  });

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    busy = true;
    error = '';
    try {
      await onsave(path);
    } catch (err) {
      error = err instanceof ApiError && err.code === 'exists' ? t('pe.saveAs.exists') : failure(err);
    } finally {
      busy = false;
    }
  }
</script>

<dialog
  bind:this={dialog}
  aria-label={t('pe.saveAs')}
  oncancel={(e) => {
    e.preventDefault();
    onclose();
  }}
  onkeydown={(e) => e.stopPropagation()}
>
  <form onsubmit={submit}>
    <h2>{t('pe.saveAs')}</h2>
    <label>
      {t('pe.saveAs.name')}
      <input class="input mono" list="save-folders" bind:value={path} required spellcheck="false" />
    </label>
    <datalist id="save-folders">
      {#each folders as f (f)}<option value={`${f}${path.split('/').pop()}`}></option>{/each}
    </datalist>
    <p class="hint">{t('pe.saveAs.hint')}</p>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="row">
      <button type="button" class="btn" onclick={onclose}>{t('pe.ask.cancel')}</button>
      <button type="submit" class="btn primary" disabled={busy || !path.trim()}>{t('wf.save')}</button>
    </div>
  </form>
</dialog>

<style>
  dialog {
    width: min(480px, 92vw);
    padding: 20px;
    border: 1px solid var(--line-strong);
    border-radius: 10px;
    background: var(--card);
    color: var(--text);
  }

  dialog::backdrop {
    background: rgb(0 0 0 / 0.35);
  }

  form {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  h2 {
    margin: 0;
    font-size: 16px;
  }

  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 13px;
  }

  .hint {
    margin: 0;
    font-size: 12px;
    color: var(--muted);
  }

  .error {
    margin: 0;
    font-size: 13px;
    color: var(--negative);
    overflow-wrap: anywhere;
  }

  .row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
