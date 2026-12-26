<script lang="ts">
  // A question asked in the page: what to do with work that would be lost.
  import { onMount } from 'svelte';
  import { i18n } from '../i18n.svelte';

  const t = i18n.t;
  const {
    message,
    choices,
    onpick,
    items = [],
  }: {
    message: string;
    choices: { id: string; label: string }[];
    onpick: (id: string | null) => void;
    /** What the choice is about, one per line. */
    items?: string[];
  } = $props();

  let dialog: HTMLDialogElement;
  onMount(() => dialog.showModal());
</script>

<dialog
  bind:this={dialog}
  aria-label={message}
  oncancel={(e) => {
    e.preventDefault();
    onpick(null);
  }}
  onkeydown={(e) => e.stopPropagation()}
>
  <p>{message}</p>
  {#if items.length}
    <ul>
      {#each items as item, i (i)}<li class="mono">{item}</li>{/each}
    </ul>
  {/if}
  <div class="row">
    <button type="button" class="btn" onclick={() => onpick(null)}>{t('pe.ask.cancel')}</button>
    <!-- The first choice is the one most likely wanted. -->
    {#each [...choices].reverse() as c, i (c.id)}
      <button type="button" class="btn" class:primary={i === choices.length - 1} onclick={() => onpick(c.id)}>{c.label}</button>
    {/each}
  </div>
</dialog>

<style>
  dialog {
    max-width: min(440px, 92vw);
    padding: 20px;
    border: 1px solid var(--line-strong);
    border-radius: 10px;
    background: var(--card);
    color: var(--text);
  }

  dialog::backdrop {
    background: rgb(0 0 0 / 0.35);
  }

  p {
    margin: 0 0 16px;
    overflow-wrap: anywhere;
  }

  ul {
    max-height: 40vh;
    overflow: auto;
    margin: -8px 0 16px;
    padding-left: 18px;
    font-size: 13px;
    overflow-wrap: anywhere;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
