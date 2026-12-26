<script lang="ts">
  import type { Schedules } from './schedules.svelte';
  import type { Schedule } from '../pipeline';
  import { CalendarClock, Plus, Trash2, X } from '@lucide/svelte';
  import {
    ALL_MONTHS,
    timetableOf,
    withUnit,
    type Rule,
    type TimeMode,
    type Unit,
  } from '../scheduleTime';
  import { findingText } from '../designCheck';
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

  const examples = [
    ['weekdays', '0 9 * * 1-5'],
    ['quarter', '*/15 9-17 * * 1-5'],
    ['monthEnd', '0 23 L * *'],
    ['monday2', '0 8 * * 1#2'],
    ['lastFriday', '0 18 * * 5L'],
    ['first', '30 6 1 * *'],
  ] as const;
  const cronFields = ['minute', 'hour', 'day', 'month', 'weekday'] as const;

  const toggled = (all: number[], n: number, on: boolean) =>
    on ? [...all, n].sort((a, b) => a - b) : all.filter((x) => x !== n);
  const checked = (e: Event) => (e.currentTarget as HTMLInputElement).checked;
  const value = (e: Event) => (e.currentTarget as HTMLSelectElement).value;

  // The next starts follow the form, a moment after the last change.
  const shown = $derived(sch.form ? JSON.stringify(timetableOf(sch.form)) : null);
  $effect(() => {
    const when = shown;
    const timer = setTimeout(() => sch.preview(when ? JSON.parse(when) : null), 250);
    return () => clearTimeout(timer);
  });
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
            value={f.every}
            onchange={(e) => sch.setEvery(value(e) as Rule['every'])}
          >
            <option value="minutes">{t('sch.kind.minutes')}</option>
            <option value="day">{t('sch.kind.day')}</option>
            <option value="week">{t('sch.kind.week')}</option>
            <option value="month">{t('sch.kind.month')}</option>
            <option value="cron">{t('sch.kind.cron')}</option>
          </select>
        </label>
        {#if f.every === 'week'}
          <fieldset class="field days">
            <legend>{t('sch.days')}</legend>
            {#each sch.weekdays as name, i (i)}
              <label class="day">
                <input
                  type="checkbox"
                  checked={f.days.includes(i + 1)}
                  onchange={(e) => {
                    const on = (e.currentTarget as HTMLInputElement).checked;
                    f.days = on ? [...f.days, i + 1].sort() : f.days.filter((d) => d !== i + 1);
                  }}
                />{name}
              </label>
            {/each}
          </fieldset>
        {:else if f.every === 'month'}
          <label class="field">
            <span>{t('sch.monthBy')}</span>
            <select class="select" value={f.monthBy} onchange={(e) => (f.monthBy = value(e) as Rule['monthBy'])}>
              <option value="date">{t('sch.monthBy.date')}</option>
              <option value="weekday">{t('sch.monthBy.weekday')}</option>
            </select>
          </label>
          {#if f.monthBy === 'weekday'}
            <label class="field">
              <span>{t('sch.week')}</span>
              <select class="select" value={f.week} onchange={(e) => (f.week = Number(value(e)))}>
                {#each [1, 2, 3, 4, 5, -1] as n (n)}
                  <option value={n}>{sch.weekName(n)}</option>
                {/each}
              </select>
            </label>
            <label class="field">
              <span>{t('sch.weekday')}</span>
              <select class="select" value={f.weekday} onchange={(e) => (f.weekday = Number(value(e)))}>
                {#each sch.weekdays as name, i (i)}
                  <option value={i + 1}>{name}</option>
                {/each}
              </select>
            </label>
          {:else}
            <fieldset class="field days wide">
              <legend>{t('sch.monthDays')}</legend>
              <span class="grid">
                {#each { length: 30 } as _, i (i)}
                  <label class="day">
                    <input
                      type="checkbox"
                      checked={f.monthDays.includes(i + 1)}
                      onchange={(e) => (f.monthDays = toggled(f.monthDays, i + 1, checked(e)))}
                    />{i + 1}
                  </label>
                {/each}
              </span>
              <label class="day">
                <input
                  type="checkbox"
                  checked={f.monthDays.includes(31)}
                  onchange={(e) => (f.monthDays = toggled(f.monthDays, 31, checked(e)))}
                />{t('sch.lastDay')}
              </label>
            </fieldset>
          {/if}
          <fieldset class="field days wide">
            <legend>{t('sch.months')}</legend>
            <label class="day">
              <input
                type="checkbox"
                checked={f.months.length === 12}
                onchange={(e) => (f.months = checked(e) ? [...ALL_MONTHS] : [])}
              />{t('sch.desc.everyMonth')}
            </label>
            {#each sch.months as name, i (i)}
              <label class="day">
                <input
                  type="checkbox"
                  checked={f.months.includes(i + 1)}
                  onchange={(e) => (f.months = toggled(f.months, i + 1, checked(e)))}
                />{name}
              </label>
            {/each}
            {#if !f.months.length}<span class="caution small">{t('sch.noMonths')}</span>{/if}
          </fieldset>
        {:else if f.every === 'cron'}
          <label class="field cron">
            <span>{t('sch.cron')}</span>
            <input class="input mono" bind:value={f.expr} spellcheck="false" autocomplete="off" required />
          </label>
          <div class="wide cron-help">
            <ol class="parts" aria-label={t('sch.cron.parts')}>
              {#each cronFields as name, i (name)}
                <li>
                  <span class="mono">{f.expr.startsWith('@') ? '' : (f.expr.trim().split(/\s+/)[i] ?? '')}</span>
                  <span class="muted small">{t(`sch.cron.field.${name}`)}</span>
                </li>
              {/each}
            </ol>
            <p class="muted small">{t('sch.cron.help')}</p>
            {#if f.notAsCron}<p class="caution small">{t('sch.cron.notAsCron')}</p>{/if}
            <p class="examples">
              <span class="muted small">{t('sch.cron.examples')}</span>
              {#each examples as [key, expr] (key)}
                <button class="link" type="button" title={expr} onclick={() => (f.expr = expr)}>
                  {t(`sch.cron.example.${key}`)}
                </button>
              {/each}
            </p>
          </div>
        {/if}
        {#if f.every !== 'minutes' && f.every !== 'cron'}
          <label class="field">
            <span>{t('sch.mode')}</span>
            <select
              class="select"
              value={f.at.mode}
              onchange={(e) => (f.at.mode = (e.currentTarget as HTMLSelectElement).value as TimeMode)}
            >
              <option value="times">{t('sch.mode.times')}</option>
              <option value="between">{t('sch.mode.between')}</option>
            </select>
          </label>
          {#if f.at.mode === 'times'}
            <fieldset class="field days">
              <legend>{t('sch.time')}</legend>
              {#each f.at.times as _, i (i)}
                <span class="day">
                  <input
                    class="input mono"
                    type="time"
                    aria-label={i ? `${t('sch.time')} ${i + 1}` : t('sch.time')}
                    bind:value={f.at.times[i]}
                    required
                  />
                  {#if f.at.times.length > 1}
                    <button
                      class="icon"
                      type="button"
                      title={t('sch.removeTime')}
                      aria-label={`${t('sch.removeTime')} ${i + 1}`}
                      onclick={() => f.at.times.splice(i, 1)}
                    >
                      <X size={14} strokeWidth={1.5} />
                    </button>
                  {/if}
                </span>
              {/each}
              <button class="link" type="button" disabled={f.at.times.length >= 48} onclick={() => f.at.times.push('12:00')}>
                <Plus size={14} strokeWidth={1.5} />{t('sch.addTime')}
              </button>
            </fieldset>
          {:else}
            <label class="field">
              <span>{t('sch.from')}</span>
              <input class="input mono" type="time" bind:value={f.at.from} required />
            </label>
            <label class="field">
              <span>{t('sch.to')}</span>
              <input class="input mono" type="time" bind:value={f.at.to} required />
            </label>
          {/if}
        {/if}
        {#if f.every === 'minutes' || (f.every !== 'cron' && f.at.mode === 'between')}
          {@const hours = f.at.interval.unit === 'hours'}
          <label class="field">
            <span>{t('sch.interval')}</span>
            <input
              class="input mono"
              type="number"
              min={hours ? 1 : 5}
              max={hours ? 24 : 1440}
              bind:value={f.at.interval.n}
              required
            />
          </label>
          <label class="field">
            <span>{t('sch.unit')}</span>
            <select
              class="select"
              value={f.at.interval.unit}
              onchange={(e) =>
                (f.at.interval = withUnit(f.at.interval, (e.currentTarget as HTMLSelectElement).value as Unit))}
            >
              <option value="minutes">{t('sch.unit.minutes')}</option>
              <option value="hours">{t('sch.unit.hours')}</option>
            </select>
          </label>
        {/if}
        {#if f.every !== 'minutes' && f.every !== 'cron' && f.at.mode === 'between'}
          <p class="muted small">{t('sch.betweenHint')}</p>
        {/if}
        <label class="field">
          <span>{t('sch.catchUp')}</span>
          <select class="select" bind:value={f.catch_up}>
            <option value="once">{t('sch.catchUp.once')}</option>
            <option value="skip">{t('sch.catchUp.skip')}</option>
          </select>
        </label>
        <label class="field">
          <span>{t('sch.finishBy')}</span>
          <input class="input mono" type="time" bind:value={f.finish_by} />
        </label>
        <label class="field">
          <span>{t('sch.maxMinutes')}</span>
          <input class="input mono" type="number" min="1" max="10080" bind:value={f.max_minutes} />
        </label>
        <p class="muted small wide">{t('sch.limitHint')}</p>
        {#if f.id !== null}
          <label class="check">
            <input type="checkbox" bind:checked={f.replace} disabled={!answer || !!problem} />{t('sch.replace')}
          </label>
        {:else}
          <p class="muted small">{t('sch.what', { name: p.name || t(isWf ? 'pe.untitledWf' : 'pe.untitled') })}</p>
        {/if}
        <div class="wide next" role="status">
          {#if sch.problem}
            <p class="note bad">{sch.problem}</p>
          {:else if sch.next.length}
            <p class="small"><strong>{sch.describe(timetableOf(f))}</strong></p>
            <p class="muted small">{t(f.every === 'minutes' ? 'sch.nextRunsAbout' : 'sch.nextRuns')}</p>
            <ol class="mono small">
              {#each sch.next as ms (ms)}
                <li>{sch.nextAt(ms)}</li>
              {/each}
            </ol>
          {/if}
        </div>
        <div class="sch-acts">
          <button class="btn" type="button" onclick={() => (sch.form = null)}>{t('sch.cancel')}</button>
          <button class="btn" type="submit" disabled={f.every === 'month' && !f.months.length}><CalendarClock size={16} strokeWidth={1.5} />{t('sch.save')}</button>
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
                {#each x.findings as f (f.code + f.message)}
                  <span class="caution small">{findingText(f)}</span>
                {/each}
                {#if x.stopped}
                  <span class="caution small">{t('sch.stopped')}</span>
                {/if}
                {#if x.skipped}
                  <span class="caution small">
                    {t('sch.skipped', { n: i18n.number(x.skipped.count), at: when(x.skipped.last_at) })}
                  </span>
                {/if}
                {#if x.finish_by}
                  <span class="muted small">{t('sch.limit.by', { time: x.finish_by })}</span>
                {/if}
                {#if x.max_minutes}
                  <span class="muted small">{t('sch.limit.within', { n: i18n.number(x.max_minutes) })}</span>
                {/if}
                {#if x.overdue}
                  <span class="caution small overdue">
                    {t('sch.overdue', { id: x.overdue.run, at: when(x.overdue.due_at) })}
                  </span>
                {/if}
                {#if x.forecast?.late}
                  <span class="caution small forecast">{t('sch.forecast.late', { at: when(x.forecast.ends_at) })}</span>
                {/if}
                {#if x.forecast?.slower}
                  <span class="caution small">{t('sch.forecast.slower')}</span>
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

<style>
  .wide {
    flex-basis: 100%;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(10, minmax(0, 1fr));
    gap: 4px;
    width: 100%;
    max-width: 440px;
  }
  .cron {
    flex: 1 1 240px;
  }
  .cron-help p {
    margin: 6px 0 0;
  }
  .parts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .parts li {
    display: flex;
    flex-direction: column;
    align-items: center;
    min-width: 64px;
    padding: 4px 8px;
    border: 1px solid var(--line);
    border-radius: 6px;
  }
  .examples {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    align-items: baseline;
  }
  .next p {
    margin: 0 0 4px;
  }
  .next ol {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
</style>
