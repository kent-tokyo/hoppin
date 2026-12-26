// Scheduled runs: the list and the form to add or change one.
// Opening a schedule's pipeline stays with the editor, which owns the pipeline.

import { ApiError } from '../api';
import { i18n } from '../i18n.svelte';
import {
  deleteSchedule,
  previewSchedule,
  saveSchedule,
  schedules as listSchedules,
  type CatchUp,
  type Pipeline,
  type Schedule,
  type Timetable,
} from '../pipeline';
import { DEFAULT_CRON, ruleOf, timetableOf, toCron, toInterval, type Rule } from '../scheduleTime';
import { failure } from './failure';

const t = i18n.t;

/** A new schedule (id null) or a change to one. */
export interface ScheduleForm extends Rule {
  id: number | null;
  name: string;
  enabled: boolean;
  catch_up: CatchUp;
  /** Time limits; empty: none. */
  finish_by: string;
  max_minutes: number | null;
  replace: boolean;
  /** Switched to cron from times one expression cannot say. */
  notAsCron: boolean;
}

export class Schedules {
  show = $state(false);
  list = $state<Schedule[]>([]);
  form = $state<ScheduleForm | null>(null);
  error = $state('');
  /** The next starts of the form's timetable, or what is wrong with it. */
  next = $state<number[]>([]);
  problem = $state('');
  #asked = 0;
  /** Short weekday names, Monday first, in the page's language. */
  weekdays = $derived(
    [1, 2, 3, 4, 5, 6, 7].map((d) => new Date(2024, 0, d).toLocaleDateString(i18n.locale, { weekday: 'short' })),
  );
  /** Short month names, January first. */
  months = $derived(
    Array.from({ length: 12 }, (_, m) => new Date(2024, m, 1).toLocaleDateString(i18n.locale, { month: 'short' })),
  );
  #pipeline: () => Pipeline;
  #isWorkflow: () => boolean;

  constructor(pipeline: () => Pipeline, isWorkflow: () => boolean) {
    this.#pipeline = pipeline;
    this.#isWorkflow = isWorkflow;
  }

  load = async () => {
    try {
      this.list = await listSchedules();
      this.error = '';
    } catch (e) {
      this.error = failure(e);
    }
  };

  add = () => {
    this.error = '';
    this.form = {
      id: null,
      name: this.#pipeline().name || t(this.#isWorkflow() ? 'pe.untitledWf' : 'pe.untitled'),
      enabled: true,
      ...ruleOf(),
      catch_up: 'once',
      finish_by: '',
      max_minutes: null,
      replace: true,
      notAsCron: false,
    };
  };

  edit = (x: Schedule) => {
    this.error = '';
    this.form = {
      id: x.id,
      name: x.name,
      enabled: x.enabled,
      ...ruleOf($state.snapshot(x.when)),
      catch_up: x.catch_up,
      finish_by: x.finish_by ?? '',
      max_minutes: x.max_minutes ?? null,
      replace: false,
      notAsCron: false,
    };
  };

  /** Switches the kind of repeat; cron starts from what the form said. */
  setEvery = (every: Rule['every']) => {
    const f = this.form;
    if (!f) return;
    if (every === 'cron' && f.every !== 'cron') {
      const expr = toCron(timetableOf($state.snapshot(f)));
      f.expr = expr ?? DEFAULT_CRON;
      f.notAsCron = expr === null;
    }
    f.every = every;
  };

  /** Asks for the next starts of `when` (null: nothing to show). */
  preview = async (when: Timetable | null) => {
    const asked = ++this.#asked;
    if (!when) {
      this.next = [];
      this.problem = '';
      return;
    }
    try {
      const { next } = await previewSchedule(when);
      if (asked !== this.#asked) return;
      this.next = next;
      this.problem = '';
    } catch (e) {
      if (asked !== this.#asked) return;
      this.next = [];
      this.problem = this.#why(e);
    }
  };

  #why(e: unknown): string {
    if (!(e instanceof ApiError) || !e.code || e.code === 'sch_invalid') return failure(e);
    const field = e.params.field ? t(`sch.cron.field.${e.params.field}`) : '';
    return t(`err.${e.code}`, { ...e.params, field });
  }

  submit = async () => {
    if (!this.form) return;
    const f = $state.snapshot(this.form);
    try {
      await saveSchedule({
        id: f.id ?? undefined,
        name: f.name,
        enabled: f.enabled,
        when: timetableOf(f),
        catch_up: f.catch_up,
        finish_by: f.finish_by || undefined,
        max_minutes: f.max_minutes ?? undefined,
        pipeline: f.id === null || f.replace ? $state.snapshot(this.#pipeline()) : undefined,
      });
      this.form = null;
      await this.load();
    } catch (e) {
      this.error = failure(e);
    }
  };

  toggle = async (x: Schedule, enabled: boolean) => {
    try {
      await saveSchedule({
        id: x.id,
        name: x.name,
        enabled,
        when: $state.snapshot(x.when),
        catch_up: x.catch_up,
        finish_by: x.finish_by,
        max_minutes: x.max_minutes,
      });
      await this.load();
    } catch (e) {
      this.error = failure(e);
    }
  };

  remove = async (x: Schedule) => {
    if (!confirm(t('sch.deleteConfirm', { name: x.name }))) return;
    try {
      await deleteSchedule(x.id);
      if (this.form?.id === x.id) this.form = null;
      await this.load();
    } catch (e) {
      this.error = failure(e);
    }
  };

  nextAt(ms: number): string {
    return new Date(ms).toLocaleString(i18n.locale, {
      weekday: 'short',
      month: 'numeric',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    });
  }

  describe(w: Timetable): string {
    if (w.every === 'minutes') return this.#every(w.minutes);
    if (w.every === 'cron') return t('sch.desc.cron', { expr: w.expr });
    const time =
      'from' in w
        ? t('sch.desc.between', {
            from: w.from,
            to: w.to < w.from ? t('sch.desc.nextDay', { time: w.to }) : w.to,
            every: this.#every(w.minutes),
          })
        : 'times' in w
          ? w.times.join(', ')
          : w.time;
    switch (w.every) {
      case 'day':
        return t('sch.desc.day', { time });
      case 'week':
        return t('sch.desc.week', { days: w.days.map((d) => this.weekdays[d - 1]).join(' '), time });
      case 'month': {
        const months = w.months?.length
          ? w.months.map((m) => this.months[m - 1]).join(', ')
          : t('sch.desc.everyMonth');
        let day: string;
        if (w.week !== undefined && w.weekday !== undefined) {
          day = `${this.weekName(w.week)} ${this.weekdays[w.weekday - 1]}`;
        } else {
          const days = w.days ?? [w.day ?? 1];
          const numbered = days.filter((d) => d !== 31);
          day = [
            numbered.length ? t('sch.desc.days', { days: numbered.map((d) => i18n.number(d)).join(', ') }) : '',
            days.includes(31) ? t('sch.lastDay') : '',
          ]
            .filter(Boolean)
            .join(', ');
        }
        return t('sch.desc.month', { months, day, time });
      }
    }
  }

  weekName(week: number): string {
    return t(week < 0 ? 'sch.week.last' : `sch.week.${week}`);
  }

  #every(minutes: number): string {
    const { n, unit } = toInterval(minutes);
    return t(unit === 'hours' ? 'sch.desc.hours' : 'sch.desc.minutes', { n: i18n.number(n) });
  }
}
