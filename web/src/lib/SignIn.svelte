<script lang="ts">
  import { i18n } from './i18n.svelte';
  import { access, changePassword, reason, signIn } from './access.svelte';

  /** `change`: the user chooses a new password. */
  const { change = false, ondone }: { change?: boolean; ondone: () => void } = $props();

  const t = i18n.t;
  let user = $state('');
  let old = $state('');
  let fresh = $state('');
  let again = $state('');
  let busy = $state(false);
  let error = $state('');

  async function send(e: SubmitEvent) {
    e.preventDefault();
    if (busy) return;
    error = '';
    if (change && fresh !== again) {
      error = t('acc.differ');
      return;
    }
    busy = true;
    try {
      if (change) await changePassword(old, fresh);
      else await signIn(user, old);
      ondone();
    } catch (err) {
      error = reason(err);
    } finally {
      busy = false;
    }
  }
</script>

<form class="card" onsubmit={send} aria-labelledby="sign-title">
  <h1 id="sign-title">{t(change ? 'acc.change' : 'acc.signIn')}</h1>
  {#if change && access.me?.must_change}<p class="muted">{t('acc.mustChange')}</p>{/if}
  {#if !change}
    <label>{t('acc.name')}
      <!-- svelte-ignore a11y_autofocus -->
      <input class="input" bind:value={user} autocomplete="username" autocapitalize="none" spellcheck="false" autofocus required />
    </label>
  {/if}
  <label>{t(change ? 'acc.old' : 'acc.password')}
    <input class="input" type="password" bind:value={old} autocomplete="current-password" required />
  </label>
  {#if change}
    <label>{t('acc.new')}
      <input class="input" type="password" bind:value={fresh} autocomplete="new-password" minlength="10" required />
      <span class="muted small">{t('acc.newHint')}</span>
    </label>
    <label>{t('acc.again')}
      <input class="input" type="password" bind:value={again} autocomplete="new-password" required />
    </label>
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <button class="btn primary" disabled={busy}>{t(change ? 'acc.change' : 'acc.signIn')}</button>
</form>

<style>
  .card {
    width: 100%;
    max-width: 380px;
    margin: 48px auto;
    padding: 24px;
    display: flex;
    flex-direction: column;
    gap: 16px;
    border: 1px solid var(--line);
    border-radius: var(--r-card);
    background: var(--card);
    box-shadow: var(--shadow-sm);
  }
  h1 { margin: 0; font-size: 20px; }
  p { margin: 0; line-height: 1.6; }
  label { display: flex; flex-direction: column; gap: 6px; font-size: 13px; }
  .muted { color: var(--muted); }
  .small { font-size: 12px; }
  .error { color: var(--negative); overflow-wrap: anywhere; }
</style>
