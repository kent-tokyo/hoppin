<script lang="ts">
  import { onMount } from 'svelte';
  import { i18n, LOCALES, LOCALE_NAMES, type Locale } from './lib/i18n.svelte';
  import { ApiError, health, inspectFile, type Preview, type ReadOptions } from './lib/api';
  import DropZone from './lib/DropZone.svelte';
  import Result from './lib/Result.svelte';
  import ReplaceReview from './lib/ReplaceReview.svelte';
  import ExcelResult from './lib/ExcelResult.svelte';
  import LibraryView from './lib/LibraryView.svelte';
  import MapView from './lib/MapView.svelte';
  import PipelineEditor from './lib/PipelineEditor.svelte';
  import HopReport from './lib/HopReport.svelte';
  import Recovery from './lib/Recovery.svelte';
  import OutputCompare from './lib/OutputCompare.svelte';
  import VerifyMigration from './lib/VerifyMigration.svelte';
  import AiSettings from './lib/AiSettings.svelte';
  import AuditView from './lib/AuditView.svelte';
  import PromoteView from './lib/PromoteView.svelte';
  import ReferenceCatalog from './lib/ReferenceCatalog.svelte';
  import ApprovalsView from './lib/ApprovalsView.svelte';
  import SignIn from './lib/SignIn.svelte';
  import { appearance, THEMES, type Theme } from './lib/theme.svelte';
  import UserSettings from './lib/UserSettings.svelte';
  import Workflows from './lib/Workflows.svelte';
  import { access, signOut } from './lib/access.svelte';
  import { ChevronDown, Settings } from '@lucide/svelte';
  import { library } from './lib/library.svelte';
  import { DEFAULT_EXCEL, EXCEL_NAME, inspectExcel, type ExcelOptions, type ExcelPreview } from './lib/excel';

  const t = i18n.t;

  let version = $state('');
  // The hash lets each tool be opened directly or restored on reload.
  const viewFromHash = () => location.hash === '#/reference-data' ? 'reference-data' : location.hash === '#/recovery' ? 'recovery' : location.hash === '#/output-compare' ? 'output-compare' : location.hash === '#/library' ? 'library' : location.hash === '#/map' ? 'map' : location.hash === '#/audit' ? 'audit' : location.hash === '#/promote' ? 'promote' : location.hash === '#/approvals' ? 'approvals' : location.hash === '#pipeline' ? 'pipeline' : location.hash === '#/replace' ? 'replace' : location.hash === '#/hop-report' ? 'hop-report' : location.hash === '#/settings' ? 'settings' : location.hash === '#/workflows' ? 'workflows' : 'inspect';
  let view = $state<'reference-data' | 'inspect' | 'library' | 'map' | 'audit' | 'promote' | 'approvals' | 'pipeline' | 'replace' | 'hop-report' | 'output-compare' | 'recovery' | 'settings' | 'workflows'>(viewFromHash());
  const me = $derived(access.me);
  const signedOut = $derived(!!me?.users && (!me.name || access.expired));
  /** Users who are not administrators have one page. */
  const page = $derived(me && !me.admin ? 'workflows' : view);
  let changing = $state(false);
  let more = $state<HTMLDetailsElement>();

  /** Opened with no page named: the files there are to run, else a file to check. */
  async function start() {
    await access.load();
    if (location.hash || (access.me && !access.me.admin)) return;
    await library.load();
    if (!location.hash && !file && library.files.length) view = 'library';
  }

  async function leave() {
    // What is in the editor must not stay for the next one here.
    if (localStorage.getItem('hoppin.pipeline') && access.me?.admin && !confirm(t('acc.leave'))) return;
    await signOut();
    localStorage.removeItem('hoppin.pipeline');
    location.href = '/';
  }
  /** Picked in the library, for the editor to open. */
  let toOpen = $state<string | null>(null);
  /** Whether the editor is to show the schedule form for it. */
  let toSchedule = $state(false);
  function openInEditor(path: string, schedule = false) {
    toOpen = path;
    toSchedule = schedule;
    location.hash = '#pipeline';
  }
  let file = $state<File | null>(null);
  let preview = $state<Preview | null>(null);
  let error = $state('');
  let loading = $state(false);
  let options = $state<ReadOptions>({ encoding: '', delimiter: '' });
  let excel = $state<ExcelPreview | null>(null);
  let excelOptions = $state<ExcelOptions>({ ...DEFAULT_EXCEL });
  const isExcel = $derived(!!file && EXCEL_NAME.test(file.name));
  // Ignores answers to requests that a newer one replaced.
  let request = 0;

  $effect(() => {
    document.documentElement.lang = i18n.locale;
  });

  onMount(() => {
    health().then((h) => (version = h?.version ?? ''));
    void start();
    const outside = (e: MouseEvent) => {
      if (more?.open && !more.querySelector('summary')!.contains(e.target as Node)) more.open = false;
    };
    window.addEventListener('click', outside);
    const onExpired = () => (access.expired = true);
    window.addEventListener('hoppin:sign-in', onExpired);
    const onHash = () => (view = viewFromHash());
    window.addEventListener('hashchange', onHash);
    return () => {
      window.removeEventListener('hashchange', onHash);
      window.removeEventListener('hoppin:sign-in', onExpired);
      window.removeEventListener('click', outside);
    };
  });

  /** The error in the UI language when the server gave a code for it. */
  function errorText(e: unknown): string {
    if (e instanceof ApiError) {
      if (e.offline) return t('error.server');
      if (e.code && i18n.has(`err.${e.code}`)) return t(`err.${e.code}`, e.params);
    }
    return String((e as Error).message);
  }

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
      error = errorText(e);
    } finally {
      if (id === request) loading = false;
    }
  }

  // A bad option keeps the last good preview on screen, under the error.
  async function readExcel(f: File, opts: ExcelOptions) {
    const id = ++request;
    loading = true;
    error = '';
    try {
      const p = await inspectExcel(f, opts, i18n.locale);
      if (id === request) excel = p;
    } catch (e) {
      if (id !== request) return;
      error = errorText(e);
    } finally {
      if (id === request) loading = false;
    }
  }

  function choose(f: File) {
    file = f;
    preview = null;
    excel = null;
    if (EXCEL_NAME.test(f.name)) {
      excelOptions = { ...DEFAULT_EXCEL };
      readExcel(f, excelOptions);
    } else {
      options = { encoding: '', delimiter: '' };
      read(f, options);
    }
  }

  function reread(opts: ReadOptions) {
    options = opts;
    if (file) read(file, opts);
  }

  function rereadExcel(opts: ExcelOptions) {
    excelOptions = opts;
    if (file) readExcel(file, opts);
  }

  function reset() {
    request++;
    file = null;
    preview = null;
    excel = null;
    error = '';
    loading = false;
  }
</script>

<div class="shell">
  <header class="bar">
    <a class="brand" href="/" onclick={(e) => { e.preventDefault(); reset(); history.replaceState(null, '', '/'); view = 'inspect'; void start(); }}>
      <svg class="mark" viewBox="0 0 32 32" aria-hidden="true">
        <rect x="3" y="3" width="26" height="26" rx="6" />
        <path d="M11 9v14M21 9v14M11 16h10" />
      </svg>
      <span>Hoppin</span>
    </a>
    {#if me?.admin && !signedOut}
    <nav class="crumbs" aria-label="Hoppin">
      <span class="tabs">
      {#if me.users}<a href="#/workflows" aria-current={view === 'workflows' ? 'page' : undefined}>{t('wf.title')}</a>{/if}
      <a href="#/library" aria-current={view === 'library' ? 'page' : undefined}>{t('nav.library')}</a>
      <a href="#/map" aria-current={view === 'map' ? 'page' : undefined}>{t('nav.map')}</a>
      <a href="#pipeline" aria-current={view === 'pipeline' ? 'page' : undefined}>{t('nav.pipeline')}</a>
      <a href="#inspect" aria-current={view === 'inspect' ? 'page' : undefined}>{t('nav.inspect')}</a>
      <a href="#/replace" aria-current={view === 'replace' ? 'page' : undefined}>{t('nav.replace')}</a>
      </span>
      <details class="more" bind:this={more}>
        {#if view === 'reference-data' || view === 'recovery' || view === 'output-compare' || view === 'hop-report' || view === 'audit' || view === 'promote' || view === 'approvals'}
          <summary aria-current="page">{t(view === 'reference-data' ? 'ref.title' : view === 'recovery' ? 'recovery.nav' : view === 'output-compare' ? 'outputDiff.nav' : view === 'audit' ? 'audit.title' : view === 'promote' ? 'promote.title' : view === 'approvals' ? 'approval.title' : 'nav.migration')}<ChevronDown size={14} strokeWidth={1.5} /></summary>
        {:else}
          <summary>{t('nav.more')}<ChevronDown size={14} strokeWidth={1.5} /></summary>
        {/if}
        <div>
          <a href="#/reference-data" aria-current={view === 'reference-data' ? 'page' : undefined}>{t('ref.title')}</a>
          <a href="#/recovery" aria-current={view === 'recovery' ? 'page' : undefined}>{t('recovery.nav')}</a>
          <a href="#/output-compare" aria-current={view === 'output-compare' ? 'page' : undefined}>{t('outputDiff.nav')}</a>
          <a href="#/audit" aria-current={view === 'audit' ? 'page' : undefined}>{t('audit.title')}</a>
          <a href="#/promote" aria-current={view === 'promote' ? 'page' : undefined}>{t('promote.title')}</a>
          <a href="#/approvals" aria-current={view === 'approvals' ? 'page' : undefined}>{t('approval.title')}</a>
          <a href="#/hop-report" aria-current={view === 'hop-report' ? 'page' : undefined}>{t('nav.migration')}</a>
        </div>
      </details>
    </nav>
    {/if}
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
      <label class="theme">
        <span class="visually-hidden">{t('theme')}</span>
        <select
          class="select"
          title={t('theme')}
          value={appearance.theme}
          onchange={(e) => appearance.set((e.currentTarget as HTMLSelectElement).value as Theme)}
        >
          {#each THEMES as theme (theme)}
            <option value={theme}>{t(`theme.${theme}`)}</option>
          {/each}
        </select>
      </label>
      {#if me?.name && !signedOut}
        <span class="who">{me.name}</span>
        {#if !me.must_change}<button class="btn ghost sm" onclick={() => (changing = !changing)}>{t('acc.password')}</button>{/if}
        <button class="btn sm" onclick={leave}>{t('acc.signOut')}</button>
      {/if}
      {#if me?.admin && !signedOut}<a class="gear" href="#/settings" title={t('nav.settings')} aria-label={t('nav.settings')} aria-current={view === 'settings' ? 'page' : undefined}>
        <Settings size={18} strokeWidth={1.5} />
      </a>{/if}
      {#if version}<span class="version mono">v{version}</span>{/if}
    </div>
  </header>

  {#if signedOut}
    <main><SignIn ondone={() => access.signedIn()} /></main>
  {:else if me?.must_change || changing}
    <main><SignIn change ondone={() => { changing = false; void access.load(); }} /></main>
  {/if}
  {#if me && (!me.users || (me.name && !me.must_change))}
  <!-- Kept while signing in again or changing the password: work in it is not lost. -->
  <main class:wide={page === 'pipeline' || page === 'workflows' || page === 'map'} hidden={signedOut || changing}>
    {#if page === 'workflows'}
      <Workflows />
    {:else if page === 'pipeline'}
      <PipelineEditor openPath={toOpen} scheduleOnOpen={toSchedule} onopened={() => { toOpen = null; toSchedule = false; }} />
    {:else if page === 'map'}
      <MapView onopen={openInEditor} />
    {:else if page === 'library'}
      <LibraryView onopen={openInEditor} onschedule={(path) => openInEditor(path, true)} />
    {:else if page === 'audit'}
      <AuditView />
    {:else if page === 'promote'}
      <PromoteView />
    {:else if page === 'approvals'}
      <ApprovalsView me={me?.name ?? null} />
    {:else if page === 'reference-data'}
      <ReferenceCatalog />
    {:else if page === 'recovery'}
      <Recovery />
    {:else if page === 'output-compare'}
      <OutputCompare />
      <VerifyMigration />
    {:else if page === 'settings'}
      <AiSettings />
      <UserSettings />
    {:else if page === 'hop-report'}
      <HopReport />
    {:else if page === 'replace'}
      <ReplaceReview />
    {:else if file && isExcel}
      <ExcelResult
        {file}
        preview={excel}
        {loading}
        {error}
        options={excelOptions}
        onreread={rereadExcel}
        onreset={reset}
        onchoose={choose}
      />
    {:else if file && (preview || loading || error)}
      <Result {file} {preview} {loading} {error} {options} onreread={reread} onreset={reset} onchoose={choose} />
    {:else}
      <DropZone onchoose={choose} />
    {/if}
  </main>
  {/if}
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

  /* shadcn Tabs: a muted track, the current tab raised on it. */
  .crumbs {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    height: 36px;
    padding: 3px;
    border-radius: var(--radius);
    background: var(--raised);
  }

  .tabs {
    display: inline-flex;
    gap: 2px;
    height: 100%;
    min-width: 0;
  }

  .crumbs a,
  .crumbs summary {
    height: 100%;
    display: inline-flex;
    align-items: center;
    padding: 0 12px;
    border-radius: calc(var(--radius) - 3px);
    color: var(--muted);
    font-size: 14px;
    font-weight: 500;
    text-decoration: none;
    transition:
      color var(--fast) var(--ease),
      background-color var(--fast) var(--ease);
  }
  .more {
    position: relative;
    height: 100%;
    flex: none;
  }
  .crumbs summary {
    gap: 4px;
    cursor: pointer;
    list-style: none;
    white-space: nowrap;
  }
  .crumbs summary::-webkit-details-marker {
    display: none;
  }
  .more > div {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
    z-index: 30;
    display: grid;
    min-width: 180px;
    padding: 4px;
    background: var(--card);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    box-shadow: var(--shadow-sm);
  }
  .more > div a {
    height: 34px;
  }
  .crumbs summary:hover,
  .crumbs a:hover {
    color: var(--text);
  }
  .crumbs summary[aria-current='page'],
  .crumbs a[aria-current='page'] {
    background: var(--card);
    color: var(--text);
    box-shadow: var(--shadow-sm);
  }

  .gear {
    display: inline-flex;
    padding: 6px;
    border-radius: var(--radius);
    color: var(--muted);
  }
  .gear:hover,
  .gear[aria-current='page'] {
    color: var(--text);
    background: var(--raised);
  }

  main[hidden] {
    display: none;
  }

  .who {
    font-size: 14px;
    font-weight: 500;
  }

  main.wide {
    max-width: none;
    padding-top: 24px;
  }

  .bar-end {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 16px;
  }

  .lang .select,
  .theme .select {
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

  /* Seven tabs do not fit beside the menus below this: they get their own row. */
  @media (max-width: 1100px) {
    .bar {
      gap: 8px 16px;
      height: auto;
      min-height: 56px;
      flex-wrap: wrap;
      padding-top: 10px;
      padding-bottom: 10px;
    }
    .crumbs { order: 3; width: 100%; flex-shrink: 0; }
    .tabs { overflow-x: auto; }
  }
  .crumbs a { white-space: nowrap; }

  @media (max-width: 720px) {
    .bar {
      padding-left: 16px;
      padding-right: 16px;
    }
    .version { display: none; }
    main {
      padding: 16px;
    }
  }
</style>
