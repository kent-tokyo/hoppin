<script lang="ts">
  import { onMount } from 'svelte';
  import { X } from '@lucide/svelte';
  import { i18n } from '../i18n.svelte';

  let { onclose }: { onclose: () => void } = $props();
  const t = i18n.t;
  const mod = navigator.platform.startsWith('Mac') ? '⌘' : 'Ctrl';
  let dialog: HTMLDialogElement;
  onMount(() => dialog.showModal());

  const rows = $derived([
    [t('pe.keys.undo'), `${mod} + Z`],
    [t('pe.keys.redo'), `${mod} + Shift + Z`],
    [t('pe.keys.copy'), `${mod} + C`],
    [t('pe.keys.paste'), `${mod} + V`],
    [t('pe.keys.duplicate'), `${mod} + D`],
    [t('pe.keys.all'), `${mod} + A`],
    [t('pe.keys.delete'), 'Delete'],
    [t('pe.keys.clear'), 'Esc'],
    [t('pe.keys.add'), t('pe.keys.addHow')],
    [t('pe.keys.box'), t('pe.keys.boxHow')],
    [t('pe.keys.pan'), t('pe.keys.panHow')],
    [t('pe.keys.zoom'), t('pe.keys.zoomHow')],
    [t('pe.keys.insert'), t('pe.keys.insertHow')],
    [t('pe.keys.help'), '?'],
  ]);
</script>

<dialog bind:this={dialog} aria-label={t('pe.keys.title')} {onclose} onkeydown={(e) => e.stopPropagation()}>
  <header>
    <h2>{t('pe.keys.title')}</h2>
    <button class="icon" aria-label={t('pe.close')} title={t('pe.close')} onclick={onclose}><X size={16} strokeWidth={1.5} /></button>
  </header>
  <dl>
    {#each rows as [what, how] (what)}
      <dt>{what}</dt>
      <dd class="mono">{how}</dd>
    {/each}
  </dl>
</dialog>

<style>
  dialog { width: min(520px, 92vw); max-height: 80vh; margin: auto; padding: 16px; border: 1px solid var(--line-strong); border-radius: var(--r-card); background: var(--card); color: var(--text); }
  dialog::backdrop { background: rgb(0 0 0 / 0.4); }
  header { display: flex; align-items: center; }
  h2 { flex: 1; font-size: 15px; font-weight: 600; }
  .icon { display: inline-grid; place-items: center; width: 32px; height: 32px; border: 0; border-radius: var(--r-control); background: none; color: var(--text-2); cursor: pointer; }
  dl { display: grid; grid-template-columns: auto 1fr; gap: 6px 16px; margin: 12px 0 0; font-size: 13px; }
  dt { color: var(--text-2); }
  dd { margin: 0; font-size: 12px; }
</style>
