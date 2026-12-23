<script lang="ts">
  import type { Schedules } from './schedules.svelte';
  import type { Schedule } from '../pipeline';
  import { CalendarClock, Plus, Trash2, X } from '@lucide/svelte';
  import { type Timetable } from '../pipeline';
  import { i18n } from '../i18n.svelte';

  let {
    sch,
    answer,
    problem,
    p,
    isWf,
    openSchedule,
    when,
    onclose,
  }: {
    sch: Schedules;
    answer: unknown;
    problem: unknown;
    p: { name: string };
    isWf: boolean;
    openSchedule: (x: Schedule) => unknown;
    when: (ms: number) => string;
    onclose: () => void;
  } = $props();

  const t = i18n.t;
</script>

<section class="preview history schedules" aria-label={t('sch.title')}>
  <header>
    <h2>{t('sch.title')}</h2>
    <span class="muted small">{t('sch.hint')}</span>
    <span class="spacer"></span>
    {#if !sch.form}
      <button class="link" onclick={sch.add} disabled={!answer || !!problem}>
        <Plus size={14} strokeWidth={1.5} />{t('sch.add')}
      </button>
    {/if}
    <button class="icon" title={t('pe.close')} aria-label={t('pe.close')} onclick={onclose}>
      <X size={16} strokeWidth={1.5} />
    </button>
  </header>
  <div class="rows">
    {#if sch.error}<p class="note bad">{sch.error}</p>{/if}
    {#if sch.form}
      {@const f = sch.form}
      <form
        class="sch-form"
        onsubmit={(e) => {
          e.preventDefault();
          sch.submit();
        }}
      >
        <label class="field">
          <span>{t('sch.name')}</span>
          <input class="input" bind:value={f.name} required />
        </label>
        <label class="field">
          <span>{t('sch.every')}</span>
          <select
            class="select"
            value={f.when.every}
            onchange={(e) => sch.setEvery((e.currentTarget as HTMLSelectElement).value as Timetable['every'])}
          >
            <option value="minutes">{t('sch.kind.minutes')}</option>
            <option value="day">{t('sch.kind.day')}</option>
            <option value="week">{t('sch.kind.week')}</option>
            <option value="month">{t('sch.kind.month')}</option>
          </select>
        </label>
        {#if f.when.every === 'minutes'}
          <label class="field">
            <span>{t('sch.minutes')}</span>
            <input class="input mono" type="number" min="5" max="1440" bind:value={f.when.minutes} required />
          </label>
        {:else}
          {#if f.when.every === 'week'}
            {@const w = f.when}
            <fieldset class="field days">
              <legend>{t('sch.days')}</legend>
              {#each sch.weekdays as name, i (i)}
                <label class="day">
                  <input
                    type="checkbox"
                    checked={w.days.includes(i + 1)}
                    onchange={(e) => {
                      const on = (e.currentTarget as HTMLInputElement).checked;
                      w.days = on ? [...w.days, i + 1].sort() : w.days.filter((d) => d !== i + 1);
                    }}
                  />{name}
                </label>
              {/each}
            </fieldset>
          {:else if f.when.every === 'month'}
            <label class="field">
              <span>{t('sch.day')}</span>
              <input class="input mono" type="number" min="1" max="31" bind:value={f.when.day} required />
            </label>
          {/if}
          <label class="field">
            <span>{t('sch.time')}</span>
            <input class="input mono" type="time" bind:value={f.when.time} required />
          </label>
        {/if}
        <label class="field">
          <span>{t('sch.catchUp')}</span>
          <select class="select" bind:value={f.catch_up}>
            <option value="once">{t('sch.catchUp.once')}</option>
            <option value="skip">{t('sch.catchUp.skip')}</option>
          </select>
        </label>
        {#if f.id !== null}
          <label class="check">
            <input type="checkbox" bind:checked={f.replace} disabled={!answer || !!problem} />{t('sch.replace')}
          </label>
        {:else}
          <p class="muted small">{t('sch.what', { name: p.name || t(isWf ? 'pe.untitledWf' : 'pe.untitled') })}</p>
        {/if}
        <div class="sch-acts">
          <button class="btn" type="button" onclick={() => (sch.form = null)}>{t('sch.cancel')}</button>
          <button class="btn" type="submit"><CalendarClock size={16} strokeWidth={1.5} />{t('sch.save')}</button>
        </div>
      </form>
    {/if}
    {#if sch.list.length}
      <table class="data">
        <thead>
          <tr>
            <th scope="col">{t('sch.on')}</th>
            <th scope="col">{t('sch.name')}</th>
            <th scope="col">{t('sch.every')}</th>
            <th scope="col">{t('sch.next')}</th>
            <th scope="col"></th>
          </tr>
        </thead>
        <tbody>
          {#each sch.list as x (x.id)}
            <tr>
              <td>
                <input
                  type="checkbox"
                  checked={x.enabled}
                  aria-label={t('sch.onFor', { name: x.name })}
                  onchange={(e) => sch.toggle(x, (e.currentTarget as HTMLInputElement).checked)}
                />
              </td>
              <td class="what">
                {x.name}
                <span class="muted small">{x.pipeline || t(x.kind === 'workflow' ? 'pe.untitledWf' : 'pe.untitled')}</span>
                {#if x.needs_env.length}
                  <span class="caution small">{t('sch.needsEnv', { names: x.needs_env.join(', ') })}</span>
                {/if}
                {#if x.missed}
                  <span class="caution small missed">
                    {t('sch.missed', { n: i18n.number(x.missed.count), from: when(x.missed.first_at), to: when(x.missed.last_at) })}
                    {x.missed.run ? t('sch.caughtUp', { id: x.missed.run }) : t('sch.notCaughtUp')}
                  </span>
                {/if}
              </td>
              <td>{sch.describe(x.when)}</td>
              <td class="mono">{x.enabled && x.next_at ? sch.nextAt(x.next_at) : t('sch.off')}</td>
              <td class="acts">
                <button class="link" onclick={() => openSchedule(x)}>{t('pe.history.open')}</button>
                <button class="link" onclick={() => sch.edit(x)}>{t('sch.edit')}</button>
                <button class="link" onclick={() => sch.remove(x)}>
                  <Trash2 size={14} strokeWidth={1.5} />{t('sch.delete')}
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {:else if !sch.form && !sch.error}
      <p class="note">{t('sch.empty')}</p>
    {/if}
  </div>
</section>
