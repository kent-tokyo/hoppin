<script lang="ts">
  import { Copy, Check, FolderSearch, TriangleAlert } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import {
    ApiError,
    findFiles,
    formatPeriod,
    planReplace,
    runReplace,
    type RunAnswer,
    type FoundFile,
    type PlanAnswer,
    type ReplaceForm,
  } from './api';

  const t = i18n.t;
  const STORAGE_KEY = 'hoppin.replace.form';

  const PRESETS = [
    ['this-month', 'rp.preset.this'],
    ['last-month,this-month', 'rp.preset.lastthis'],
    ['last-3-months', 'rp.preset.last3'],
    ['this-year', 'rp.preset.year'],
  ] as const;

  function initialForm(): ReplaceForm {
    const blank: ReplaceForm = {
      folder: '',
      pattern: '*.csv',
      table: '',
      period_kind: 'month',
      period_column: '',
      columns: [],
      sum_columns: [],
      period: 'last-month,this-month',
      on_missing: 'skip',
      same_month: 'all',
      skip_unrecognized: false,
      period_from_name: 'strict',
      today: '',
      connection: '',
    };
    try {
      const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? 'null');
      return saved ? { ...blank, ...saved } : blank;
    } catch {
      return blank;
    }
  }

  let form = $state<ReplaceForm>(initialForm());
  let files = $state<FoundFile[]>([]);
  let headers = $state<string[]>([]);
  let searched = $state(false);
  let answer = $state<PlanAnswer | null>(null);
  let error = $state('');
  let busy = $state(false);
  let copied = $state('');
  let running = $state(false);
  let done = $state<RunAnswer | null>(null);
  let runError = $state('');

  $effect(() => {
    const snapshot = JSON.stringify(form);
    localStorage.setItem(STORAGE_KEY, snapshot);
    answer = null;
    done = null;
    runError = '';
  });

  // Columns to pick from: the first file's header, plus anything already chosen.
  const choices = $derived([...new Set([...headers, ...form.columns])]);
  const counts = $derived.by(() => {
    const c = { replace: 0, skip: 0, del: 0 };
    for (const m of answer?.plan.months ?? []) {
      if (m.action === 'replace') c.replace++;
      else if (m.action === 'skip') c.skip++;
      else c.del++;
    }
    return c;
  });

  function message(e: unknown): string {
    return e instanceof ApiError && e.offline ? t('error.server') : String((e as Error).message);
  }

  async function search() {
    busy = true;
    error = '';
    try {
      const r = await findFiles(form.folder, form.pattern);
      files = r.files;
      headers = r.headers;
      if (form.columns.length === 0) form.columns = [...r.headers];
      searched = true;
    } catch (e) {
      error = message(e);
    } finally {
      busy = false;
    }
  }

  async function review() {
    busy = true;
    error = '';
    // The period column is loaded too: the plan deletes by it.
    if (form.period_column && !form.columns.includes(form.period_column)) {
      form.columns = [form.period_column, ...form.columns];
    }
    const snapshot = JSON.stringify(form);
    try {
      const result = await planReplace(JSON.parse(snapshot));
      if (snapshot === JSON.stringify(form)) answer = result;
    } catch (e) {
      if (snapshot === JSON.stringify(form)) {
        answer = null;
        error = message(e);
      }
    } finally {
      busy = false;
    }
  }

  // Loads what was reviewed; the server refuses when it changed since.
  async function run() {
    if (!answer || running) return;
    const values = { table: form.table, replace: counts.replace, del: counts.del };
    if (!confirm(t('rp.confirm', values))) return;
    running = true;
    done = null;
    runError = '';
    try {
      done = await runReplace($state.snapshot(form), answer.plan.digest);
    } catch (e) {
      if (e instanceof ApiError && e.code === 'changed') runError = t('rp.changed');
      else if (e instanceof ApiError && e.code === 'busy') runError = t('rp.busy');
      else runError = message(e);
    } finally {
      running = false;
    }
  }

  function toggle(list: 'columns' | 'sum_columns', c: string) {
    const has = form[list].includes(c);
    // Keep the file's column order.
    form[list] = has ? form[list].filter((x) => x !== c) : choices.filter((x) => x === c || form[list].includes(x));
  }

  async function copy(text: string, which: string) {
    try {
      await navigator.clipboard.writeText(text);
      copied = which;
      setTimeout(() => (copied = ''), 1500);
    } catch {
      // Clipboard blocked: the text stays selectable.
    }
  }

  function fileName(path: string): string {
    return path.split(/[\\/]/).pop() ?? path;
  }
</script>

<section class="replace">
  <header class="head">
    <h1>{t('rp.title')}</h1>
    <p class="lead">{t('rp.body')}</p>
  </header>

  <div class="grid">
    <form
      class="form"
      onsubmit={(e) => {
        e.preventDefault();
        review();
      }}
    >
      <fieldset>
        <legend>{t('rp.files')}</legend>
        <label class="field">
          <span>{t('rp.folder')}</span>
          <input class="input mono" bind:value={form.folder} placeholder="C:\Data\売上明細" spellcheck="false" />
        </label>
        <div class="row">
          <label class="field grow">
            <span>{t('rp.pattern')}</span>
            <input class="input mono" bind:value={form.pattern} placeholder="売上明細表_*.csv" spellcheck="false" />
          </label>
          <button type="button" class="btn" onclick={search} disabled={busy || !form.folder}>
            <FolderSearch size={16} strokeWidth={1.5} />
            {t('rp.find')}
          </button>
        </div>
        <label class="check">
          <input type="checkbox" bind:checked={form.skip_unrecognized} />
          <span>{t('rp.skipUnknown')}</span>
        </label>
        {#if searched}
          <div class="found">
            <span class="muted mono tabular">{t('rp.found', { count: i18n.number(files.length) })}</span>
            <ul>
              {#each files.slice(0, 8) as f (f.path)}
                <li>
                  <span class="fname">{f.name}</span>
                  <span class="mono muted">{f.months.map(formatPeriod).join(' ')}</span>
                </li>
              {/each}
              {#if files.length > 8}<li class="muted">…</li>{/if}
            </ul>
          </div>
        {/if}
      </fieldset>

      <fieldset>
        <legend>{t('rp.target')}</legend>
        <label class="field">
          <span>{t('rp.table')}</span>
          <input class="input mono" bind:value={form.table} placeholder="SALES_DB.PUBLIC.MONTHLY_SALES" spellcheck="false" />
        </label>
        <label class="field">
          <span>{t('pe.db.snowflakeName')}</span>
          <input class="input mono" bind:value={form.connection} autocomplete="off" spellcheck="false" />
        </label>
        <div class="row">
          <label class="field grow">
            <span>{t('rp.periodColumn')}</span>
            <input class="input" bind:value={form.period_column} list="hoppin-headers" placeholder="年月" />
          </label>
          <label class="field">
            <span class="visually-hidden">{t('rp.periodColumn')}</span>
            <select class="select" bind:value={form.period_kind}>
              <option value="month">{t('rp.kind.month')}</option>
              <option value="date">{t('rp.kind.date')}</option>
            </select>
          </label>
        </div>
        <datalist id="hoppin-headers">
          {#each headers as h (h)}<option value={h}></option>{/each}
        </datalist>
        {#if choices.length}
          <div class="field">
            <span>{t('rp.columns')}</span>
            <div class="chips">
              {#each choices as c (c)}
                <button type="button" class="chip" aria-pressed={form.columns.includes(c)} onclick={() => toggle('columns', c)}>
                  {c}
                </button>
              {/each}
            </div>
          </div>
          <div class="field">
            <span>{t('rp.sums')}</span>
            <div class="chips">
              {#each form.columns as c (c)}
                <button type="button" class="chip" aria-pressed={form.sum_columns.includes(c)} onclick={() => toggle('sum_columns', c)}>
                  {c}
                </button>
              {/each}
            </div>
          </div>
        {/if}
      </fieldset>

      <fieldset>
        <legend>{t('rp.period')}</legend>
        <div class="chips">
          {#each PRESETS as [value, key] (value)}
            <button type="button" class="chip" aria-pressed={form.period === value} onclick={() => (form.period = value)}>
              {t(key)}
            </button>
          {/each}
        </div>
        <input class="input mono" bind:value={form.period} aria-label={t('rp.period')} spellcheck="false" />
        <label class="field">
          <span>{t('rp.missing')}</span>
          <select class="select" bind:value={form.on_missing}>
            <option value="skip">{t('rp.missing.skip')}</option>
            <option value="error">{t('rp.missing.error')}</option>
            <option value="delete">{t('rp.missing.delete')}</option>
          </select>
        </label>
      </fieldset>

      <button class="btn primary" type="submit" disabled={busy}>{t('rp.review')}</button>
    </form>

    <div class="result">
      {#if error}
        <div class="error" role="alert">
          <TriangleAlert size={18} strokeWidth={1.5} />
          <p class="mono">{error}</p>
        </div>
      {/if}

      {#if answer}
        {@const plan = answer.plan}
        <section class="panel ledger" aria-labelledby="rp-result">
          <div class="panel-head">
            <h2 id="rp-result">{t('rp.result')}</h2>
            <span class="muted mono">{t('rp.runMonth', { month: formatPeriod(plan.run_month) })}</span>
          </div>
          <p class="summary">{t('rp.summary', { replace: counts.replace, skip: counts.skip, del: counts.del })}</p>
          <ol class="months">
            {#each plan.months as m (m.month)}
              <li class={m.action}>
                <span class="m mono tabular">{formatPeriod(m.month)}</span>
                <span class="action">{t(`rp.action.${m.action}`)}</span>
                <span class="files">
                  {#each m.files as f (f)}<span class="fname">{fileName(f)}</span>{/each}
                </span>
              </li>
            {/each}
          </ol>
          {#if plan.unknown_files.length}
            <div class="note caution">
              <h3>{t('rp.unknown')}</h3>
              <p class="mono">{plan.unknown_files.map(fileName).join(', ')}</p>
            </div>
          {/if}
          {#if plan.duplicate_files.length}
            <div class="note">
              <h3>{t('rp.duplicates')}</h3>
              <p class="mono">{plan.duplicate_files.map(fileName).join(', ')}</p>
            </div>
          {/if}
        </section>

        <section class="panel" aria-labelledby="rp-run">
          <h2 id="rp-run">{t('rp.run')}</h2>
          <p class="muted small">{t('rp.runNote')}</p>
          {#if plan.digest}
            <button type="button" class="btn primary run" onclick={run} disabled={running || busy}>
              {running ? t('rp.running') : t('rp.execute')}
            </button>
          {/if}
          {#if done}
            <p role="status">
              {done.unchanged ? t('rp.done.unchanged') : t('rp.done', { rows: i18n.number(done.rows), id: done.load_id })}
            </p>
          {/if}
          {#if runError}<p class="run-error mono" role="alert">{runError}</p>{/if}
          {#each [['dry', answer.command], ['execute', answer.command_execute]] as [which, cmd] (which)}
            <div class="cmd">
              <div class="cmd-head">
                <span>{t(`rp.${which}`)}</span>
                <button type="button" class="btn small" onclick={() => copy(cmd, which)}>
                  {#if copied === which}<Check size={16} strokeWidth={1.5} />{t('rp.copied')}{:else}<Copy size={16} strokeWidth={1.5} />{t('rp.copy')}{/if}
                </button>
              </div>
              <pre class="mono">{cmd}</pre>
            </div>
          {/each}
          {#if plan.sql}
            <details>
              <summary>{t('rp.sql')}</summary>
              <pre class="mono sql">{plan.sql}</pre>
            </details>
          {/if}
        </section>
      {:else if !error}
        <div class="placeholder">
          <p>{t('rp.empty')}</p>
        </div>
      {/if}
    </div>
  </div>
</section>

<style>
  .replace {
    display: flex;
    flex-direction: column;
    gap: 24px;
  }

  h1 {
    font-size: 28px;
    line-height: 1.25;
    font-weight: 600;
  }

  .lead {
    margin-top: 8px;
    color: var(--text-2);
    max-width: 48rem;
  }

  .grid {
    display: grid;
    grid-template-columns: 400px minmax(0, 1fr);
    gap: 24px;
    align-items: start;
  }

  .form {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  fieldset {
    margin: 0;
    padding: 20px;
    border: 1px solid var(--line);
    border-radius: var(--r-card);
    background: var(--card);
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }

  legend {
    float: left;
    width: 100%;
    padding: 0;
    font-size: 15px;
    font-weight: 600;
  }

  .field {
    display: grid;
    gap: 4px;
    font-size: 13px;
    color: var(--text-2);
  }

  .row {
    display: flex;
    gap: 8px;
    align-items: end;
  }

  .grow {
    flex: 1;
    min-width: 0;
  }

  .input {
    height: 36px;
    width: 100%;
    padding: 0 12px;
    border-radius: var(--r-control);
    border: 1px solid var(--line-strong);
    background: var(--card);
    color: var(--text);
    font-size: 13px;
    transition: border-color var(--fast) var(--ease);
  }
  .input:hover {
    border-color: var(--muted);
  }

  .select {
    color: var(--text);
  }

  .check {
    display: flex;
    gap: 8px;
    align-items: center;
    font-size: 13px;
    color: var(--text-2);
    cursor: pointer;
  }
  .check input {
    accent-color: var(--accent);
    width: 16px;
    height: 16px;
    margin: 0;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .chip {
    height: 28px;
    padding: 0 12px;
    border-radius: 6px;
    border: 1px solid var(--line-strong);
    background: var(--card);
    color: var(--text-2);
    font-size: 13px;
    cursor: pointer;
    transition:
      background-color var(--fast) var(--ease),
      border-color var(--fast) var(--ease),
      color var(--fast) var(--ease);
  }
  .chip:hover {
    background: var(--raised);
  }
  /* Selected chips stay neutral: the accent is kept for the months that change. */
  .chip[aria-pressed='true'] {
    border-color: var(--text-2);
    background: var(--raised);
    color: var(--text);
    font-weight: 500;
  }

  .found ul {
    list-style: none;
    margin: 8px 0 0;
    padding: 0;
    font-size: 13px;
  }
  .found li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 4px 0;
    border-top: 1px solid var(--line);
  }
  .found li:first-child {
    border-top: 0;
  }

  .fname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .muted {
    color: var(--muted);
    font-size: 12px;
  }
  .small {
    font-size: 13px;
  }

  .btn:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .btn.small {
    height: 28px;
    padding: 0 10px;
    font-size: 12px;
    box-shadow: none;
  }
  .form .btn.primary,
  .btn.run {
    align-self: flex-start;
  }
  .run-error {
    color: var(--negative);
    font-size: 13px;
    overflow-wrap: anywhere;
  }

  .result {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
  }

  .placeholder {
    padding: 48px 32px;
    border: 1px dashed var(--line-strong);
    border-radius: var(--r-card);
    color: var(--muted);
    text-align: center;
  }

  .error {
    display: flex;
    gap: 12px;
    padding: 16px 20px;
    border-radius: var(--r-card);
    background: var(--negative-soft);
    color: var(--negative);
  }
  .error p {
    color: var(--text);
    font-size: 13px;
  }
  .error :global(svg) {
    flex: none;
    margin-top: 2px;
  }

  .panel {
    border-radius: var(--r-card);
    border: 1px solid var(--line);
    background: var(--card);
    padding: 20px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .panel h2 {
    font-size: 15px;
    font-weight: 600;
  }

  .panel-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 16px;
  }

  .summary {
    color: var(--text-2);
  }

  /* The months as ledger rows: what happens to each. */
  .months {
    list-style: none;
    margin: 0;
    padding: 0;
    border-top: 2px solid var(--line-strong);
  }

  .months li {
    display: grid;
    grid-template-columns: 96px 176px minmax(0, 1fr);
    align-items: center;
    gap: 16px;
    min-height: 44px;
    padding: 8px 0 8px 12px;
    border-bottom: 1px solid var(--line);
    box-shadow: inset 3px 0 0 var(--line-strong);
  }

  .months .m {
    font-size: 15px;
    font-weight: 500;
  }

  .months .action {
    font-size: 13px;
  }

  .months .replace {
    box-shadow: inset 3px 0 0 var(--accent);
  }
  .months .replace .action {
    color: var(--accent);
  }
  .months .skip {
    color: var(--muted);
  }
  .months .delete {
    box-shadow: inset 3px 0 0 var(--negative);
    background: var(--negative-soft);
  }
  .months .delete .action {
    color: var(--negative);
  }

  .months .files {
    display: flex;
    flex-direction: column;
    font-size: 13px;
    min-width: 0;
  }

  .note h3 {
    font-size: 13px;
    font-weight: 600;
  }
  .note p {
    font-size: 12px;
    color: var(--text-2);
    overflow-wrap: anywhere;
  }
  .note.caution h3 {
    color: var(--caution);
  }

  .cmd {
    border: 1px solid var(--line);
    border-radius: var(--r-control);
    overflow: hidden;
  }

  .cmd-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 4px 4px 4px 12px;
    background: var(--raised);
    font-size: 13px;
    color: var(--text-2);
  }

  pre {
    margin: 0;
    padding: 12px;
    font-size: 12px;
    line-height: 1.6;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: all;
  }

  details summary {
    cursor: pointer;
    color: var(--text-2);
    font-size: 13px;
  }

  .sql {
    margin-top: 8px;
    max-height: 360px;
    overflow: auto;
    white-space: pre;
    user-select: text;
    border: 1px solid var(--line);
    border-radius: var(--r-control);
  }

  @media (max-width: 1100px) {
    .grid {
      grid-template-columns: 1fr;
    }
  }

  @media (max-width: 720px) {
    .months li {
      grid-template-columns: 80px 1fr;
    }
    .months .files {
      grid-column: 1 / -1;
    }
  }
</style>
