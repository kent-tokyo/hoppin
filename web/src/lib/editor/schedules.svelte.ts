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
import { failure } from './failure';

const t = i18n.t;

/** A new schedule (id null) or a change to one. */
export interface ScheduleForm {
  id: number | null;
  name: string;
  enabled: boolean;
  when: Timetable;
  catch_up: CatchUp;
  replace: boolean;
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
      when: { every: 'day', time: '07:00' },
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
      when: structuredClone($state.snapshot(x.when)),
      catch_up: x.catch_up,
      replace: false,
    };
  };

  /** Switches the form to another kind of timetable, keeping the time. */
  setEvery = (every: Timetable['every']) => {
    if (!this.form) return;
    const time = 'time' in this.form.when ? this.form.when.time : '07:00';
    this.form.when =
      every === 'minutes'
        ? { every, minutes: 60 }
        : every === 'day'
          ? { every, time }
          : every === 'week'
            ? { every, days: [1, 2, 3, 4, 5], time }
            : { every, day: 1, time };
  };

  submit = async () => {
    if (!this.form) return;
    const f = $state.snapshot(this.form);
    try {
      await saveSchedule({
        id: f.id ?? undefined,
        name: f.name,
        enabled: f.enabled,
        when: f.when,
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
    switch (w.every) {
      case 'minutes':
        return t('sch.desc.minutes', { n: i18n.number(w.minutes) });
      case 'day':
        return t('sch.desc.day', { time: w.time });
      case 'week':
        return t('sch.desc.week', { days: w.days.map((d) => this.weekdays[d - 1]).join(' '), time: w.time });
      case 'month':
        return t('sch.desc.month', { day: i18n.number(w.day), time: w.time });
    }
  }
}
