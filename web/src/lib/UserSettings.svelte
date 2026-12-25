<script lang="ts">
  import { onMount } from 'svelte';
  import { i18n } from './i18n.svelte';
  import {
    access,
    allowedFiles,
    newPassword,
    reason,
    removeRole,
    removeUser,
    saveRole,
    saveUser,
    usersAndRoles,
    type Grant,
    type Role,
    type User,
    type WorkflowFile,
  } from './access.svelte';

  const t = i18n.t;
  let users = $state<User[]>([]);
  let roles = $state<Role[]>([]);
  let files = $state<WorkflowFile[]>([]);
  let error = $state('');
  /** A first password to hand over, shown once. */
  let given = $state<{ name: string; password: string } | null>(null);
  let fresh = $state({ name: '', admin: false, roles: [] as string[] });
  let role = $state<Role | null>(null);
  let parameters = $state('');
  let isNew = $state(false);

  async function load() {
    [{ users, roles }, files] = await Promise.all([usersAndRoles(), allowedFiles()]);
  }
  onMount(() => {
    if (access.me?.users) load().catch((e) => (error = reason(e)));
  });

  async function attempt(what: () => Promise<unknown>): Promise<boolean> {
    error = '';
    try {
      await what();
      return true;
    } catch (e) {
      error = reason(e);
      return false;
    } finally {
      await load().catch(() => {});
    }
  }

  async function add(e: SubmitEvent) {
    e.preventDefault();
    const name = fresh.name.trim();
    await attempt(async () => {
      const { password } = await saveUser({ ...fresh, name, new: true });
      given = password ? { name, password } : null;
      fresh = { name: '', admin: false, roles: [] };
    });
  }

  const change = (u: User, to: Partial<User>) => attempt(() => saveUser({ ...u, ...to }));
  const toggled = (list: string[], x: string) => (list.includes(x) ? list.filter((y) => y !== x) : [...list, x]);

  async function reset(u: User) {
    if (!confirm(t('usr.resetConfirm', { name: u.name }))) return;
    await attempt(async () => (given = { name: u.name, password: (await newPassword(u.name)).password }));
  }
  const drop = (u: User) => confirm(t('usr.removeConfirm', { name: u.name })) && attempt(() => removeUser(u.name));

  // --- Roles ---------------------------------------------------------------

  /** The folders and files there are, and what the role lists besides. */
  const rows = $derived.by(() => {
    const folders = new Set<string>();
    for (const f of files) {
      const parts = f.path.split('/').slice(0, -1);
      parts.forEach((_, i) => folders.add(`${parts.slice(0, i + 1).join('/')}/**`));
    }
    const all = ['**', ...[...folders].sort(), ...files.map((f) => f.path).sort()];
    return [...all, ...(role?.grants ?? []).map((g) => g.workflow).filter((w) => !all.includes(w))];
  });
  const label = (w: string) =>
    w === '**' ? t('usr.allFiles') : w.endsWith('/**') ? t('usr.folder', { name: w.slice(0, -3) }) : w;
  const grantOf = (w: string): Grant =>
    role?.grants.find((g) => g.workflow === w) ?? { workflow: w, view: false, run: false, edit: false };

  function setGrant(w: string, key: 'view' | 'run' | 'edit', on: boolean) {
    if (!role) return;
    const g = { ...grantOf(w), [key]: on };
    // Changing a definition takes seeing it.
    if (key === 'edit' && on) g.view = true;
    if (key === 'view' && !on) g.edit = false;
    role.grants = [...role.grants.filter((x) => x.workflow !== w), g].filter((x) => x.view || x.run || x.edit);
  }

  function editRole(r: Role | null) {
    isNew = !r;
    role = r ? $state.snapshot(r) : { name: '', grants: [], parameters: [], trusted: false };
    parameters = role.parameters.join(', ');
  }

  async function keepRole(e: SubmitEvent) {
    e.preventDefault();
    if (!role) return;
    const name = role.name.trim();
    if (isNew && roles.some((r) => r.name === name)) {
      error = t('usr.roleExists', { name });
      return;
    }
    const r = { ...$state.snapshot(role), name, parameters: parameters.split(/[\s,、，]+/).filter(Boolean) };
    if (await attempt(() => saveRole(r))) role = null;
  }
  const dropRole = (r: Role) =>
    confirm(t('usr.removeRoleConfirm', { name: r.name })) && attempt(() => removeRole(r.name));
</script>

<section class="settings" aria-labelledby="users-title">
  <h2 id="users-title">{t('usr.title')}</h2>
  {#if !access.me?.users}
    <p class="muted">{t('usr.off')}</p>
    <pre class="mono">hoppin users add NAME --admin</pre>
  {:else}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    {#if given}
      <div class="card" role="status">
        <p>{t('usr.given', { name: given.name })}</p>
        <p class="mono password">{given.password}</p>
        <div><button class="btn sm" onclick={() => (given = null)}>{t('pe.close')}</button></div>
      </div>
    {/if}
    <div class="scroll">
      <table>
        <thead><tr><th scope="col">{t('acc.name')}</th><th scope="col">{t('usr.admin')}</th><th scope="col">{t('usr.roles')}</th><th scope="col"></th></tr></thead>
        <tbody>
          {#each users as u (u.name)}
            <tr>
              <th scope="row">{u.name}{#if u.must_change}<span class="muted small"> {t('usr.waiting')}</span>{/if}</th>
              <td><input type="checkbox" checked={u.admin} aria-label="{t('usr.admin')}: {u.name}" onchange={(e) => { const box = e.currentTarget; void change(u, { admin: box.checked }).then((ok) => { if (!ok) box.checked = u.admin; }); }} /></td>
              <td>
                {#if u.admin}<span class="muted small">{t('usr.everything')}</span>{:else}
                  {#each roles as r (r.name)}
                    <label class="check"><input type="checkbox" checked={u.roles.includes(r.name)} onchange={() => change(u, { roles: toggled(u.roles, r.name) })} />{r.name}</label>
                  {/each}
                {/if}
              </td>
              <td>
                <div class="acts">
                  <button class="btn sm" onclick={() => reset(u)} disabled={u.name === access.me?.name}>{t('usr.reset')}</button>
                  <button class="btn sm" onclick={() => drop(u)} disabled={u.name === access.me?.name}>{t('set.remove')}</button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <form class="card" onsubmit={add} aria-label={t('usr.add')}>
      <h3>{t('usr.add')}</h3>
      <label>{t('acc.name')}<input class="input" bind:value={fresh.name} autocomplete="off" required /></label>
      <div class="checks">
        <label class="check"><input type="checkbox" bind:checked={fresh.admin} />{t('usr.admin')}</label>
        {#if !fresh.admin}
          {#each roles as r (r.name)}
            <label class="check"><input type="checkbox" checked={fresh.roles.includes(r.name)} onchange={() => (fresh.roles = toggled(fresh.roles, r.name))} />{r.name}</label>
          {/each}
        {/if}
      </div>
      <div><button class="btn primary">{t('usr.addButton')}</button></div>
    </form>

    <h2>{t('usr.roles')}</h2>
    <p class="muted">{t('usr.rolesHint')}</p>
    {#each roles as r (r.name)}
      <div class="role">
        <strong>{r.name}</strong>
        <span class="muted small">{t('usr.grants', { n: r.grants.length })}</span>
        <span class="spacer"></span>
        <button class="btn sm" onclick={() => editRole(r)}>{t('wf.edit')}</button>
        <button class="btn sm" onclick={() => dropRole(r)}>{t('set.remove')}</button>
      </div>
    {/each}
    {#if role}
      <form class="card" onsubmit={keepRole} aria-label={t('usr.role')}>
        <label>{t('usr.roleName')}<input class="input" bind:value={role.name} disabled={!isNew} required /></label>
        <div class="scroll">
          <table class="grants">
            <thead>
              <tr>
                <th scope="col">{t('wf.title')}</th>
                <th scope="col">{t('usr.view')}</th>
                <th scope="col">{t('usr.run')}</th>
                <th scope="col">{t('usr.edit')}</th>
              </tr>
            </thead>
            <tbody>
              {#each rows as w (w)}
                {@const g = grantOf(w)}
                <tr>
                  <th scope="row" class:mono={!w.endsWith('**')}>{label(w)}</th>
                  {#each ['view', 'run', 'edit'] as const as key (key)}
                    <td><input type="checkbox" checked={g[key]} aria-label="{t(`usr.${key}`)}: {label(w)}" onchange={(e) => setGrant(w, key, e.currentTarget.checked)} /></td>
                  {/each}
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        <p class="muted small">{t('usr.permissionsHint')}</p>
        <label>{t('usr.parameters')}
          <input class="input mono" bind:value={parameters} placeholder="MONTH, STORE" />
          <span class="muted small">{t('usr.parametersHint')}</span>
        </label>
        <label class="check"><input type="checkbox" bind:checked={role.trusted} />{t('usr.trusted')}</label>
        <p class="muted small">{t('usr.trustedHint')}</p>
        <div class="acts">
          <button class="btn primary">{t('set.save')}</button>
          <button class="btn" type="button" onclick={() => (role = null)}>{t('wf.cancel')}</button>
        </div>
      </form>
    {:else}
      <div><button class="btn" onclick={() => editRole(null)}>{t('usr.addRole')}</button></div>
    {/if}
  {/if}
</section>

<style>
  .settings { width: 100%; max-width: 640px; margin: 32px auto 0; display: flex; flex-direction: column; gap: 12px; }
  h2, h3, p, pre { margin: 0; }
  h2 { font-size: 16px; }
  h3 { font-size: 14px; }
  p { line-height: 1.6; }
  pre { padding: 12px; border-radius: var(--r-control); background: var(--raised); overflow-x: auto; }
  .card { border: 1px solid var(--line); border-radius: var(--r-card); background: var(--card); padding: 16px; display: flex; flex-direction: column; gap: 12px; box-shadow: var(--shadow-sm); }
  .card > label:not(.check) { display: flex; flex-direction: column; gap: 4px; font-size: 13px; }
  .check { display: inline-flex; gap: 6px; align-items: center; margin-right: 12px; font-size: 13px; }
  .checks, .acts { display: flex; flex-wrap: wrap; gap: 8px; }
  .role { display: flex; align-items: center; gap: 12px; padding: 8px 0; border-bottom: 1px solid var(--line); }
  .spacer { flex: 1; }
  .password { font-size: 18px; user-select: all; }
  .scroll { overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; font-size: 13px; }
  th, td { padding: 8px; border-bottom: 1px solid var(--line); text-align: left; }
  thead th { color: var(--muted); font-weight: 500; }
  tbody th { font-weight: 500; overflow-wrap: anywhere; }
  .grants td, .grants thead th:not(:first-child) { width: 72px; text-align: center; }
  .muted { color: var(--muted); }
  .small { font-size: 12px; font-weight: 400; }
  .error { color: var(--negative); overflow-wrap: anywhere; }
</style>
