<script lang="ts">
  import { onMount } from 'svelte';
  import { CalendarClock, Folder, FolderInput, History, FolderOpen, Play, Search, Tag, X } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { failure } from './editor/failure';
  import { library as lib } from './library.svelte';
  import { COL, folderOf, moveFile, readTags, saveTags, type LibraryFile, type Moved, type ResultFilter } from './library';
  import { ariaSort } from './table';
  import { access } from './access.svelte';
  import { schedules, type Schedule } from './pipeline';
  import SortButton from './SortButton.svelte';
  import LibraryRun from './LibraryRun.svelte';
  import VersionsPanel from './VersionsPanel.svelte';

  let { onopen, onschedule }: { onopen: (path: string) => void; onschedule: (path: string) => void } = $props();

  const t = i18n.t;
  const RESULTS: ResultFilter[] = ['ok', 'failed', 'cancelled', 'running', 'never'];

  /** The file being changed, under its row. */
  let editing = $state<{ path: string; what: 'tags' | 'move' } | null>(null);
  let text = $state('');
  let warning = $state<Moved | null>(null);
  let problem = $state('');
  let busy = $state(false);
  /** The file whose versions are open. */
  let versions = $state<string | null>(null);
  /** Files with their run panel open. */
  let running = $state<Record<string, boolean>>({});

  /** Schedules are for administrators, or for anyone when there are no users. */
  const admin = $derived(!access.me || access.me.admin);
  let upcoming = $state<Schedule[]>([]);

  onMount(() => {
    void lib.load();
    if (admin) {
      schedules()
        .then((all) => (upcoming = all.filter((x) => x.enabled && x.next_at !== null).sort((a, b) => a.next_at! - b.next_at!).slice(0, 5)))
        .catch(() => (upcoming = []));
    }
  });

  const when = (ms: number) =>
    new Date(ms).toLocaleString(i18n.locale, { year: 'numeric', month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' });
  const value = (e: Event) => (e.currentTarget as HTMLInputElement | HTMLSelectElement).value;
  const focus = (el: HTMLInputElement) => el.focus();

  function edit(f: LibraryFile, what: 'tags' | 'move') {
    const same = editing?.path === f.path && editing.what === what;
    editing = same ? null : { path: f.path, what };
    text = what === 'tags' ? f.tags.join(', ') : folderOf(f.path);
    warning = null;
    problem = '';
  }

  async function submit(confirm = false) {
    if (!editing || busy) return;
    busy = true;
    problem = '';
    try {
      if (editing.what === 'tags') {
        await saveTags(editing.path, readTags(text));
      } else {
        const moved = await moveFile(editing.path, text, confirm);
        if (!moved.path) {
          warning = moved;
          return;
        }
      }
      editing = null;
      warning = null;
      await lib.load();
    } catch (e) {
      problem = failure(e);
    } finally {
      busy = false;
    }
  }
</script>

<section class="library" aria-labelledby="library-title">
  <header>
    <h1 id="library-title">{t('lib.title')}</h1>
    {#if lib.answer}<span class="muted mono folder-name" title={lib.answer.folder}>{lib.answer.folder}</span>{/if}
  </header>

  {#if upcoming.length}
    <section class="upcoming" aria-labelledby="upcoming-title">
      <h2 id="upcoming-title">{t('lib.upcoming')}</h2>
      <ul>
        {#each upcoming as x (x.id)}
          <li><span class="name-of">{x.name}</span><span class="muted">{when(x.next_at!)}</span></li>
        {/each}
      </ul>
    </section>
  {/if}

  <div class="tools">
    <label class="search">
      <Search size={16} strokeWidth={1.5} />
      <input
        class="input"
        type="search"
        value={lib.by.query}
        oninput={(e) => lib.set({ query: value(e) })}
        placeholder={t('lib.search')}
        aria-label={t('lib.search')}
      />
    </label>
    <select class="select" aria-label={t('lib.kind')} value={lib.by.kind} onchange={(e) => lib.set({ kind: value(e) as typeof lib.by.kind })}>
      <option value="">{t('lib.kind.all')}</option>
      <option value="pipeline">{t('pe.pipeline')}</option>
      <option value="workflow">{t('pe.workflow')}</option>
    </select>
    <select class="select" aria-label={t('lib.result')} value={lib.by.result} onchange={(e) => lib.set({ result: value(e) as ResultFilter })}>
      <option value="">{t('lib.result.all')}</option>
      {#each RESULTS as r (r)}<option value={r}>{t(`lib.result.${r}`)}</option>{/each}
    </select>
    {#if lib.narrowed}
      <button class="btn ghost" onclick={lib.clear}><X size={16} strokeWidth={1.5} />{t('lib.clear')}</button>
    {/if}
    <span class="muted count" role="status">{lib.answer ? t('lib.count', { n: i18n.number(lib.found.length), all: i18n.number(lib.files.length) }) : ''}</span>
  </div>

  {#if lib.error}<p class="bad" role="alert">{lib.error}</p>{/if}

  <div class="columns">
    <aside>
      <nav aria-label={t('lib.folders')}>
        <h2>{t('lib.folders')}</h2>
        <button class="pick" aria-pressed={lib.by.folder === null} onclick={() => lib.set({ folder: null })}>
          <span class="label">{t('lib.folders.all')}</span><span class="n">{i18n.number(lib.anywhere.length)}</span>
        </button>
        {#if lib.folders.length}
          <button class="pick" aria-pressed={lib.by.folder === ''} onclick={() => lib.set({ folder: '' })}>
            <span class="label">{t('lib.folders.top')}</span><span class="n">{i18n.number(lib.anywhere.filter((f) => !f.path.includes('/')).length)}</span>
          </button>
        {/if}
        {#each lib.folders as d (d.path)}
          <button
            class="pick"
            style:padding-left="{8 + d.depth * 16}px"
            title={d.path}
            aria-pressed={lib.by.folder === d.path}
            onclick={() => lib.set({ folder: d.path })}
          >
            <Folder size={16} strokeWidth={1.5} /><span class="label">{d.name}</span><span class="n">{i18n.number(d.count)}</span>
          </button>
        {/each}
      </nav>
      <div role="group" aria-label={t('lib.tags')}>
        <h2>{t('lib.tags')}</h2>
        {#each lib.tags as g (g.tag)}
          <button class="pick" aria-pressed={lib.by.tags.includes(g.tag)} onclick={() => lib.toggleTag(g.tag)}>
            <Tag size={16} strokeWidth={1.5} /><span class="label">{g.tag}</span><span class="n">{i18n.number(g.count)}</span>
          </button>
        {:else}
          <p class="muted hint">{t('lib.tags.none')}</p>
        {/each}
      </div>
    </aside>

    <div class="list">
      {#if lib.shown.length}
        <table>
          <thead>
            <tr>
              <th scope="col" aria-sort={ariaSort(lib.sort, COL.name)}><SortButton name={t('pe.find.name')} col={COL.name} sort={lib.sort} onsort={lib.sortBy} /></th>
              <th scope="col" aria-sort={ariaSort(lib.sort, COL.run)}><SortButton name={t('lib.lastRun')} col={COL.run} sort={lib.sort} onsort={lib.sortBy} /></th>
              <th scope="col" aria-sort={ariaSort(lib.sort, COL.modified)}><SortButton name={t('pe.find.modified')} col={COL.modified} sort={lib.sort} onsort={lib.sortBy} /></th>
              <th scope="col"><span class="visually-hidden">{t('lib.actions')}</span></th>
            </tr>
          </thead>
          <tbody>
            {#each lib.shown as f (f.path)}
              {@const open = editing?.path === f.path ? editing : null}
              <tr class:open={!!open || running[f.path] || versions === f.path}>
                <td class="what">
                  <button class="name" onclick={() => onopen(f.path)}>{f.name}</button>
                  <span class="badge secondary">{t(f.kind === 'workflow' ? 'pe.workflow' : 'pe.pipeline')}{f.format === 'hop' ? ` · ${t('pe.find.hop')}` : ''}</span>
                  {#each f.tags as g (g)}
                    <button class="badge tag" title={t('lib.tags.filter', { tag: g })} aria-pressed={lib.by.tags.includes(g)} onclick={() => lib.toggleTag(g)}>{g}</button>
                  {/each}
                  {#if f.description}<span class="line">{f.description}</span>{/if}
                  <span class="line muted mono path">{f.path}</span>
                  {#if f.problem}<span class="line bad">{f.problem}</span>{/if}
                </td>
                <td class="date">
                  {#if f.last_run}
                    <span class="result {f.last_run.result}">{t(`lib.result.${f.last_run.result}`)}</span>
                    <span class="line muted">{when(f.last_run.at)}</span>
                  {:else}<span class="muted">{t('lib.result.never')}</span>{/if}
                </td>
                <td class="date">{when(f.modified)}</td>
                <td class="acts">
                  {#if f.format !== 'hop' && !f.problem}
                    <button class="btn sm" aria-label="{t('pe.runNow')}: {f.name}" aria-expanded={!!running[f.path]} onclick={() => (running[f.path] = !running[f.path])}><Play size={14} strokeWidth={1.5} />{t('pe.runNow')}</button>
                  {/if}
                  {#if admin && f.format !== 'hop' && !f.problem}
                    <button class="btn ghost sm" title={t('lib.schedule')} aria-label="{t('lib.schedule')}: {f.name}" onclick={() => onschedule(f.path)}><CalendarClock size={16} strokeWidth={1.5} /></button>
                  {/if}
                  <button class="btn ghost sm" title={t('pe.history.open')} aria-label="{t('pe.history.open')}: {f.name}" onclick={() => onopen(f.path)}><FolderOpen size={16} strokeWidth={1.5} /></button>
                  <button
                    class="btn ghost sm"
                    title={f.format === 'hop' ? t('lib.tags.hop') : t('lib.tags.edit')}
                    aria-label="{t('lib.tags.edit')}: {f.name}"
                    aria-expanded={open?.what === 'tags'}
                    disabled={f.format === 'hop'}
                    onclick={() => edit(f, 'tags')}><Tag size={16} strokeWidth={1.5} /></button
                  >
                  {#if f.format !== 'hop'}
                    <button class="btn ghost sm" title={t('ver.title')} aria-label="{t('ver.title')}: {f.name}" aria-expanded={versions === f.path} onclick={() => (versions = versions === f.path ? null : f.path)}><History size={16} strokeWidth={1.5} /></button>
                  {/if}
                  <button class="btn ghost sm" title={t('lib.move')} aria-label="{t('lib.move')}: {f.name}" aria-expanded={open?.what === 'move'} onclick={() => edit(f, 'move')}><FolderInput size={16} strokeWidth={1.5} /></button>
                </td>
              </tr>
              {#if running[f.path]}
                <tr class="edit">
                  <td colspan="4">
                    <LibraryRun path={f.path} name={f.name} onopen={() => onopen(f.path)} onclose={() => (running[f.path] = false)} ondone={() => void lib.load()} />
                  </td>
                </tr>
              {/if}
              {#if versions === f.path}
                <tr class="edit">
                  <td colspan="4">
                    <VersionsPanel path={f.path} onclose={() => (versions = null)} onrestored={() => void lib.load()} />
                  </td>
                </tr>
              {/if}
              {#if open}
                <tr class="edit">
                  <td colspan="4">
                    <form
                      onsubmit={(e) => {
                        e.preventDefault();
                        submit(!!warning);
                      }}
                    >
                      <label for="library-edit">{t(open.what === 'tags' ? 'lib.tags.input' : 'lib.move.input')}</label>
                      <input
                        id="library-edit"
                        class="input"
                        bind:value={text}
                        oninput={() => (warning = null)}
                        list={open.what === 'move' ? 'library-folders' : undefined}
                        use:focus
                      />
                      <button class="btn primary" disabled={busy}>{t(warning ? 'lib.move.anyway' : open.what === 'tags' ? 'lib.save' : 'lib.move')}</button>
                      <button class="btn" type="button" onclick={() => (editing = null)}>{t('lib.cancel')}</button>
                      {#if open.what === 'tags' && lib.files.some((x) => x.tags.length)}
                        <span class="known">
                          {#each [...new Set(lib.files.flatMap((x) => x.tags))].filter((g) => !readTags(text).includes(g)).slice(0, 12) as g (g)}
                            <button type="button" class="badge tag" onclick={() => (text = [...readTags(text), g].join(', '))}>+ {g}</button>
                          {/each}
                        </span>
                      {/if}
                    </form>
                    {#if warning}
                      <div class="warn" role="alert">
                        {#if warning.used_by.length}
                          <p>{t('lib.move.usedBy')}</p>
                          <ul>{#each warning.used_by as u (u)}<li class="mono">{u}</li>{/each}</ul>
                        {/if}
                        {#if warning.relative.length}
                          <p>{t('lib.move.relative')}</p>
                          <ul>{#each warning.relative as r (r)}<li class="mono">{r}</li>{/each}</ul>
                        {/if}
                      </div>
                    {/if}
                    {#if problem}<p class="bad" role="alert">{problem}</p>{/if}
                  </td>
                </tr>
              {/if}
            {/each}
          </tbody>
        </table>
        {#if lib.found.length > lib.shown.length}
          <button class="btn more" onclick={lib.showMore}>{t('lib.more', { n: i18n.number(lib.found.length - lib.shown.length) })}</button>
        {/if}
        {#if lib.answer?.more}<p class="muted hint">{t('pe.find.more', { n: i18n.number(lib.files.length) })}</p>{/if}
      {:else if lib.answer}
        <p class="empty muted">{t(lib.files.length ? 'pe.find.none' : 'pe.find.empty')}</p>
      {/if}
    </div>
  </div>
  <datalist id="library-folders">{#each lib.folders as d (d.path)}<option value={d.path}></option>{/each}</datalist>
</section>

<style>
  .library { display: flex; flex-direction: column; gap: 16px; }
  header { display: flex; align-items: baseline; gap: 12px; min-width: 0; }
  h1 { font-size: 20px; font-weight: 600; white-space: nowrap; }
  h2 { padding: 0 8px 4px; font-size: 12px; font-weight: 500; color: var(--muted); }
  .muted { color: var(--muted); }
  .bad { color: var(--negative); overflow-wrap: anywhere; }
  .hint { padding: 4px 8px; font-size: 13px; }
  .folder-name { font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .upcoming { border: 1px solid var(--line); border-radius: var(--r-card); padding: 8px 12px; }
  .upcoming h2 { padding: 0 0 4px; }
  .upcoming ul { display: flex; flex-wrap: wrap; gap: 4px 24px; margin: 0; padding: 0; list-style: none; font-size: 13px; }
  .upcoming li { display: flex; gap: 8px; }
  .name-of { font-weight: 500; }

  .tools { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .search { position: relative; flex: 0 1 360px; min-width: 200px; }
  .search :global(svg) { position: absolute; left: 12px; top: 10px; color: var(--muted); pointer-events: none; }
  .search .input { width: 100%; padding-left: 36px; }
  .count { margin-left: auto; font-size: 13px; font-variant-numeric: tabular-nums; }

  .columns { display: grid; grid-template-columns: 220px minmax(0, 1fr); gap: 24px; align-items: start; }
  aside { display: flex; flex-direction: column; gap: 24px; }
  .pick {
    display: flex; align-items: center; gap: 8px; width: 100%; min-height: 32px; padding: 4px 8px;
    border: 0; border-radius: var(--r-control); background: none; color: var(--text-2); text-align: start; cursor: pointer;
  }
  .pick :global(svg) { flex: none; color: var(--muted); }
  .pick:hover { background: var(--raised); }
  .pick[aria-pressed='true'] { background: var(--raised); color: var(--text); font-weight: 500; }
  .pick .label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .pick .n { margin-left: auto; color: var(--muted); font-size: 12px; font-weight: 400; font-variant-numeric: tabular-nums; }

  .list { border: 1px solid var(--line); border-radius: var(--r-card); box-shadow: var(--shadow-sm); overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; }
  th { padding: 10px 16px; color: var(--muted); font-size: 13px; font-weight: 500; text-align: start; white-space: nowrap; }
  td { padding: 12px 16px; border-top: 1px solid var(--line); vertical-align: top; }
  .what { min-width: 280px; }
  .name { padding: 0; margin-right: 4px; border: 0; background: none; font-weight: 500; text-align: start; cursor: pointer; }
  .name:hover { text-decoration: underline; text-underline-offset: 3px; }
  .line { display: block; font-size: 13px; overflow-wrap: anywhere; }
  .path { font-size: 12px; }
  .tag { margin-left: 4px; cursor: pointer; }
  .known .tag { margin-left: 0; }
  .tag:hover { background: var(--raised); }
  .tag[aria-pressed='true'] { border-color: var(--text); color: var(--text); }
  .date { font-size: 13px; white-space: nowrap; font-variant-numeric: tabular-nums; }
  .result { font-weight: 500; }
  .result.ok { color: var(--positive); }
  .result.failed { color: var(--negative); }
  .result.partial { color: var(--caution); }
  .result.running { color: var(--accent); }
  .acts { text-align: end; white-space: nowrap; }
  .acts .btn { padding: 0 8px; }

  .edit td { border-top: 0; padding-top: 0; }
  form { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  form label { flex-basis: 100%; font-size: 13px; color: var(--text-2); }
  form .input { flex: 0 1 360px; min-width: 200px; }
  .known { display: flex; flex-wrap: wrap; gap: 4px; flex-basis: 100%; }
  .warn { margin-top: 12px; font-size: 13px; }
  .warn p { color: var(--caution); }
  .warn ul { margin: 4px 0 8px; padding-left: 20px; }
  .more { margin: 12px 16px; }
  .empty { padding: 48px 16px; text-align: center; }

  @media (max-width: 860px) {
    .columns { grid-template-columns: minmax(0, 1fr); }
    aside { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; }
  }

  /* On a phone each file is a block instead of a table row. */
  @media (max-width: 700px) {
    header { flex-wrap: wrap; }
    table, thead, tbody { display: block; }
    tr { display: flex; flex-wrap: wrap; align-items: center; border-top: 1px solid var(--line); }
    thead tr { border-top: 0; }
    th { padding: 8px 12px; }
    td { display: block; padding: 4px 12px 8px; border-top: 0; }
    .what { flex-basis: 100%; min-width: 0; padding-top: 12px; }
    .acts { margin-left: auto; }
    .edit td { flex-basis: 100%; }
    .search { min-width: 0; flex-basis: 100%; }
    form .input { min-width: 0; }
  }
</style>
