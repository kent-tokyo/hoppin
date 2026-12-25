<script lang="ts">
  import { FolderOpen } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import FilePicker from './editor/FilePicker.svelte';

  /** A path on the server: typed, or picked from the folder `hoppin serve` runs in. */
  let {
    label,
    value = $bindable(),
    folders = false,
    required = false,
  }: { label: string; value: string; folders?: boolean; required?: boolean } = $props();

  const t = i18n.t;
  const id = $props.id();
  let picking = $state(false);
  let title = $derived(t(folders ? 'pick.folder' : 'pick.file'));
</script>

<div class="path-input">
  <label for={id}>{label}</label>
  <div>
    <input {id} class="input" type="text" bind:value {required} spellcheck="false" />
    <button type="button" class="btn" aria-label={title} {title} onclick={() => (picking = true)}><FolderOpen size={16} strokeWidth={1.5} /></button>
  </div>
</div>
{#if picking}
  <FilePicker {folders} start={value} onclose={() => (picking = false)} onpick={(path) => { value = path; picking = false; }} />
{/if}

<style>
  .path-input { display: grid; gap: 6px; min-width: 0; width: 100%; max-width: 34rem; }
  label { font-weight: 600; }
  div > div { display: flex; gap: 8px; }
  input { flex: 1; min-width: 0; }
  button { padding: 0 10px; }
</style>
