<script lang="ts">
  import { onMount } from 'svelte';
  import { i18n } from './i18n.svelte';
  import { failure } from './editor/failure';
  import { ApiError } from './api';

  interface Entry {
    id: number;
    at: number;
    by: string | null;
    method: string;
    route: string;
    target: string;
    status: number;
  }

  const t = i18n.t;
  let entries = $state<Entry[]>([]);
  let kept = $state(true);
  let q = $state('');
  let problem = $state('');
  let asked = 0;

  /** Requests the log names in words; others are shown as sent. */
  const ACTIONS: [RegExp, string][] = [
    [/^POST \/api\/sign-in$/, 'signIn'],
    [/^POST \/api\/sign-out$/, 'signOut'],
    [/^POST \/api\/password$/, 'password'],
    [/^POST \/api\/(pipeline|allowed)\/run$/, 'run'],
    [/^POST \/api\/(pipeline|allowed)\/runs?\/\d+\/cancel$/, 'cancel'],
    [/^POST \/api\/pipeline\/runs\/\d+\/(again|resume)$/, 'again'],
    [/^POST \/api\/(allowed\/file|pipeline\/files\/new)$/, 'save'],
    [/^POST \/api\/pipeline\/files\/tags$/, 'tags'],
    [/^POST \/api\/pipeline\/files\/move$/, 'move'],
    [/^POST \/api\/versions\/\d+\/restore$/, 'restore'],
    [/^POST \/api\/promote\/apply$/, 'promote'],
    [/^POST \/api\/approvals\/\d+\/approve$/, 'approve'],
    [/^POST \/api\/approvals\/\d+\/reject$/, 'reject'],
    [/^POST \/api\/approvals\/folders$/, 'approvalFolders'],
    [/^POST \/api\/schedules$/, 'schedule'],
    [/^DELETE \/api\/schedules\//, 'scheduleDelete'],
    [/^POST \/api\/users(\/.*)?$/, 'user'],
    [/^DELETE \/api\/users\//, 'userDelete'],
    [/^(POST|DELETE) \/api\/roles/, 'role'],
    [/^(POST|DELETE) \/api\/connections/, 'connection'],
  ];
  const what = (e: Entry) => {
    const found = ACTIONS.find(([re]) => re.test(`${e.method} ${e.route}`));
    return found ? t(`audit.act.${found[1]}`) : `${e.method} ${e.route}`;
  };
  const when = (ms: number) => new Date(ms).toLocaleString(i18n.locale);

  async function load() {
    const id = ++asked;
    problem = '';
    try {
      const res = await fetch(`/api/audit?q=${encodeURIComponent(q.trim())}`).catch(() => {
        throw new ApiError('offline', true);
      });
      const answer = await res.json().catch(() => null);
      if (!res.ok) throw new ApiError(answer?.error ?? `HTTP ${res.status}`, false);
      if (id !== asked) return;
      entries = answer.entries;
      kept = answer.kept;
    } catch (e) {
      if (id === asked) problem = failure(e);
    }
  }
  onMount(() => void load());
</script>

<section class="audit" aria-labelledby="audit-title">
  <h1 id="audit-title">{t('audit.title')}</h1>
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void load();
    }}
  >
    <input class="input" type="search" bind:value={q} placeholder={t('audit.search')} aria-label={t('audit.search')} />
    <button class="btn">{t('audit.find')}</button>
    <a class="btn" href="/api/audit?format=csv&q={encodeURIComponent(q.trim())}" download>{t('audit.csv')}</a>
  </form>
  {#if problem}<p class="bad" role="alert">{problem}</p>{/if}
  {#if !kept}
    <p class="muted">{t('audit.off')}</p>
  {:else}
    <div class="list">
      <table>
        <thead>
          <tr>
            <th scope="col">{t('audit.time')}</th>
            <th scope="col">{t('audit.user')}</th>
            <th scope="col">{t('audit.what')}</th>
            <th scope="col">{t('audit.target')}</th>
            <th scope="col">{t('audit.result')}</th>
          </tr>
        </thead>
        <tbody>
          {#each entries as e (e.id)}
            <tr>
              <td class="date">{when(e.at)}</td>
              <td>{e.by ?? '—'}</td>
              <td>{what(e)}</td>
              <td class="mono">{e.target}</td>
              <td class:bad={e.status >= 400}>{e.status < 400 ? t('audit.ok') : e.method === 'CLI' ? t('audit.failed') : t('audit.refused', { status: e.status })}</td>
            </tr>
          {:else}
            <tr><td colspan="5" class="muted">{t('audit.none')}</td></tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style>
  .audit { display: flex; flex-direction: column; gap: 16px; }
  h1 { font-size: 20px; font-weight: 600; }
  form { display: flex; flex-wrap: wrap; gap: 8px; }
  form .input { flex: 0 1 320px; min-width: 200px; }
  .list { border: 1px solid var(--line); border-radius: var(--r-card); overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; font-size: 13px; }
  th, td { padding: 8px 12px; text-align: start; vertical-align: top; }
  th { color: var(--muted); font-weight: 500; white-space: nowrap; }
  td { border-top: 1px solid var(--line); overflow-wrap: anywhere; }
  .date { white-space: nowrap; font-variant-numeric: tabular-nums; }
  .muted { color: var(--muted); }
  .bad { color: var(--negative); }
</style>
