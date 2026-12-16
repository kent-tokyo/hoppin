<script lang="ts">
  import { onMount } from 'svelte';
  import { i18n, LOCALES, LOCALE_NAMES, type Locale } from './lib/i18n.svelte';
  import { ApiError, health, inspectFile, type Preview, type ReadOptions } from './lib/api';
  import DropZone from './lib/DropZone.svelte';
  import Result from './lib/Result.svelte';
  import ReplaceReview from './lib/ReplaceReview.svelte';

  type Screen = 'inspect' | 'replace';
  const screenFromHash = (): Screen => (location.hash === '#/replace' ? 'replace' : 'inspect');
  let screen = $state<Screen>(screenFromHash());

  const t = i18n.t;

  let version = $state('');
  let file = $state<File | null>(null);
  let preview = $state<Preview | null>(null);
  let error = $state('');
  let loading = $state(false);
  let notice = $state('');
  let options = $state<ReadOptions>({ encoding: '', delimiter: '' });
  // Ignores answers to requests that a newer one replaced.
  let request = 0;

  $effect(() => {
    document.documentElement.lang = i18n.locale;
  });

  onMount(() => {
    health().then((h) => (version = h?.version ?? ''));
    const onHash = () => (screen = screenFromHash());
    window.addEventListener('hashchange', onHash);
    return () => window.removeEventListener('hashchange', onHash);
  });

  async function read(f: File, opts: ReadOptions) {
    const id = ++request;
    loading = true;
    error = '';
    try {
      const p = await inspectFile(f, opts, i18n.locale);
      if (id === request) preview = p;
    } catch (e) {
      if (id !== request) return;
      preview = null;
      error = e instanceof ApiError && e.offline ? t('error.server') : String((e as Error).message);
    } finally {
      if (id === request) loading = false;
    }
  }

  function choose(f: File) {
    notice = '';
    if (/\.(xlsx|xlsm|xls|xlsb|ods)$/i.test(f.name)) {
      notice = t('drop.excel');
      return;
    }
    file = f;
    preview = null;
    options = { encoding: '', delimiter: '' };
    read(f, options);
  }

  function reread(opts: ReadOptions) {
    options = opts;
    if (file) read(file, opts);
  }

  function reset() {
    request++;
    file = null;
    preview = null;
    error = '';
    loading = false;
  }
</script>

<div class="shell">
  <header class="bar">
    <a class="brand" href="/" onclick={(e) => { e.preventDefault(); reset(); location.hash = '#/'; }}>
      <svg class="mark" viewBox="0 0 32 32" aria-hidden="true">
        <rect x="3" y="3" width="26" height="26" rx="6" />
        <path d="M11 9v14M21 9v14M11 16h10" />
      </svg>
      <span>Hoppin</span>
    </a>
    <nav class="tabs" aria-label="Hoppin">
      <a href="#/" aria-current={screen === 'inspect' ? 'page' : undefined}>{t('nav.inspect')}</a>
      <a href="#/replace" aria-current={screen === 'replace' ? 'page' : undefined}>{t('nav.replace')}</a>
    </nav>
    <div class="bar-end">
      <label class="lang">
        <span class="visually-hidden">{t('lang')}</span>
        <select
          class="select"
          value={i18n.locale}
          onchange={(e) => i18n.set((e.currentTarget as HTMLSelectElement).value as Locale)}
        >
          {#each LOCALES as l (l)}
            <option value={l} lang={l}>{LOCALE_NAMES[l]}</option>
          {/each}
        </select>
      </label>
      {#if version}<span class="version mono">v{version}</span>{/if}
    </div>
  </header>

  <main>
    {#if screen === 'replace'}
      <ReplaceReview />
    {:else if file && (preview || loading || error)}
      <Result {file} {preview} {loading} {error} {options} onreread={reread} onreset={reset} onchoose={choose} />
    {:else}
      <DropZone onchoose={choose} {notice} />
    {/if}
  </main>
</div>

<style>
  .shell {
    min-height: 100vh;
    display: flex;
    flex-direction: column;
  }

  .bar {
    height: 56px;
    display: flex;
    align-items: center;
    gap: 24px;
    padding: 0 32px;
    border-bottom: 1px solid var(--line);
    background: var(--card);
  }

  .brand {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    color: var(--text);
    text-decoration: none;
    font-size: 16px;
    font-weight: 600;
  }

  .mark {
    width: 20px;
    height: 20px;
    fill: none;
    stroke: var(--accent);
    stroke-width: 2.5;
    stroke-linecap: round;
  }

  .tabs {
    display: flex;
    gap: 4px;
    padding-left: 24px;
    border-left: 1px solid var(--line);
  }

  .tabs a {
    height: 32px;
    padding: 0 12px;
    display: inline-flex;
    align-items: center;
    border-radius: var(--r-control);
    color: var(--text-2);
    text-decoration: none;
    transition:
      background-color var(--fast) var(--ease),
      color var(--fast) var(--ease);
  }
  .tabs a:hover {
    background: var(--raised);
    color: var(--text);
  }
  .tabs a[aria-current='page'] {
    background: var(--raised);
    color: var(--text);
    font-weight: 500;
    box-shadow: inset 0 -2px 0 var(--accent);
  }

  .bar-end {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 16px;
  }

  .lang .select {
    height: 32px;
  }

  .version {
    color: var(--muted);
    font-size: 12px;
  }

  main {
    flex: 1;
    width: 100%;
    max-width: 1600px;
    margin: 0 auto;
    padding: 32px;
    display: flex;
    flex-direction: column;
  }

  @media (max-width: 720px) {
    .bar {
      padding: 0 16px;
      gap: 16px;
    }
    .tabs {
      padding-left: 0;
      border-left: 0;
    }
    .version {
      display: none;
    }
    main {
      padding: 16px;
    }
  }
</style>
