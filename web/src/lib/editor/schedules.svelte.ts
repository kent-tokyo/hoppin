// Scheduled runs: the list and the form to add or change one.
// Opening a schedule's pipeline stays with the editor, which owns the pipeline.

import { i18n } from '../i18n.svelte';
import {
  deleteSchedule,
  saveSchedule,
  schedules as listSchedules,
  type CatchUp,
  type Pipeline,
  type Schedule,
  type Timetable,
} from '../pipeline';
import { atOf, timeForm, toInterval, toMinutes, type TimeForm } from '../scheduleTime';
import { failure } from './failure';

const t = i18n.t;

/** A new schedule (id null) or a change to one. */
export interface ScheduleForm {
  id: number | null;
  name: string;
  enabled: boolean;
  every: Timetable['every'];
  /** Days of the week (1 Monday … 7 Sunday). */
  days: number[];
  /** Day of the month. */
  day: number;
  at: TimeForm;
  catch_up: CatchUp;
  replace: boolean;
}

function timetable(f: ScheduleForm): Timetable {
  switch (f.every) {
    case 'minutes':
      return { every: f.every, minutes: toMinutes(f.at.interval) };
    case 'day':
      return { every: f.every, ...atOf(f.at) };
    case 'week':
      return { every: f.every, days: f.days, ...atOf(f.at) };
    case 'month':
      return { every: f.every, day: f.day, ...atOf(f.at) };
  }
}

export class Schedules {
  show = $state(false);
  list = $state<Schedule[]>([]);
  form = $state<ScheduleForm | null>(null);
  error = $state('');
  /** Short weekday names, Monday first, in the page's language. */
  weekdays = $derived(
    [1, 2, 3, 4, 5, 6, 7].map((d) => new Date(2024, 0, d).toLocaleDateString(i18n.locale, { weekday: 'short' })),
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
      every: 'day',
      days: [1, 2, 3, 4, 5],
      day: 1,
      at: timeForm(),
      catch_up: 'once',
      replace: true,
    };
  };

  edit = (x: Schedule) => {
    this.error = '';
    this.form = {
      id: x.id,
      name: x.name,
      enabled: x.enabled,
      every: x.when.every,
      days: x.when.every === 'week' ? [...x.when.days] : [1, 2, 3, 4, 5],
      day: x.when.every === 'month' ? x.when.day : 1,
      at: timeForm($state.snapshot(x.when)),
      catch_up: x.catch_up,
      replace: false,
    };
  };

  submit = async () => {
    if (!this.form) return;
    const f = $state.snapshot(this.form);
    try {
      await saveSchedule({
        id: f.id ?? undefined,
        name: f.name,
        enabled: f.enabled,
        when: timetable(f),
        catch_up: f.catch_up,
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
      await saveSchedule({ id: x.id, name: x.name, enabled, when: $state.snapshot(x.when), catch_up: x.catch_up });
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
      case 'month':
        return t('sch.desc.month', { day: i18n.number(w.day), time });
    }
  }

  #every(minutes: number): string {
    const { n, unit } = toInterval(minutes);
    return t(unit === 'hours' ? 'sch.desc.hours' : 'sch.desc.minutes', { n: i18n.number(n) });
  }
}
