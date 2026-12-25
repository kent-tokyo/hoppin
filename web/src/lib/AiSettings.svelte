<script lang="ts">
  import { onMount } from 'svelte';
  import { i18n } from './i18n.svelte';
  import { chat, PROVIDERS, PROVIDER_NAME, aiStatus, listModels, setKey, type AiStatus, type Provider } from './ai.svelte';
  import { failure } from './editor/failure';

  const t = i18n.t;
  let status = $state<AiStatus | null>(null);
  let typed = $state<Record<string, string>>({});
  let busy = $state<Provider | null>(null);
  let error = $state('');
  let checked = $state<Record<string, string>>({});

  onMount(() => {
    aiStatus().then((s) => (status = s)).catch((e) => (error = failure(e)));
  });

  const source = (p: Provider) => status?.providers.find((x) => x.id === p)?.source ?? null;

  async function save(p: Provider, key: string) {
    busy = p;
    error = '';
    checked = { ...checked, [p]: '' };
    try {
      status = await setKey(p, key);
      typed[p] = '';
      chat.forgetModels(status);
    } catch (e) {
      error = failure(e);
    } finally {
      busy = null;
    }
  }

  /** Lists the models: the cheapest way to see that the key works. */
  async function check(p: Provider) {
    busy = p;
    error = '';
    checked = { ...checked, [p]: '' };
    try {
      const n = (await listModels(p)).length;
      checked = { ...checked, [p]: t('set.works', { n: i18n.number(n) }) };
    } catch (e) {
      error = failure(e);
    } finally {
      busy = null;
    }
  }
</script>

<section class="settings" aria-label={t('set.title')}>
  <h1>{t('set.title')}</h1>
  <h2>{t('set.ai')}</h2>
  <p class="muted">{t('ai.sends')}</p>
  {#if status && !status.enabled}
    <p>{t('ai.off')}</p>
  {:else if status}
    <p class="muted">{t(status.keychain ? 'set.keychain' : 'set.noKeychain')}</p>
    {#each PROVIDERS as p (p)}
      <form class="card" aria-label={PROVIDER_NAME[p]} onsubmit={(e) => { e.preventDefault(); if (typed[p]?.trim()) void save(p, typed[p]); }}>
        <h3>{PROVIDER_NAME[p]}</h3>
        <p class="state">{source(p) ? t(`set.from.${source(p)}`) : t('set.from.none')}</p>
        <label>{t('set.key')}
          <input class="input mono" type="password" autocomplete="off" spellcheck="false" bind:value={typed[p]}
            placeholder={p === 'anthropic' ? 'sk-ant-…' : 'sk-…'} />
        </label>
        <div class="row">
          <button class="btn primary" type="submit" disabled={busy === p || !typed[p]?.trim()}>{t('set.save')}</button>
          <button class="btn" type="button" disabled={busy === p || !source(p)} onclick={() => check(p)}>{t('set.check')}</button>
          <button class="btn destructive" type="button" disabled={busy === p || !source(p) || source(p) === 'env'} onclick={() => save(p, '')}>{t('set.remove')}</button>
        </div>
        {#if checked[p]}<p role="status">{checked[p]}</p>{/if}
      </form>
    {/each}
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</section>

<style>
  .settings {
    width: 100%;
    max-width: 640px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  h1,
  h2,
  h3,
  p {
    margin: 0;
  }
  h1 {
    font-size: 20px;
  }
  h2 {
    font-size: 16px;
  }
  h3 {
    font-size: 14px;
  }
  .muted,
  .state {
    color: var(--muted);
    line-height: 1.6;
  }
  .card {
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--card);
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    box-shadow: var(--shadow-sm);
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 13px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .error {
    color: var(--danger, #b91c1c);
    overflow-wrap: anywhere;
  }
</style>
