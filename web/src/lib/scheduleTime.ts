// The times of day of a schedule: what the form holds and what the server takes.

import type { At, Timetable } from './pipeline';

export type TimeMode = 'times' | 'between';
export type Unit = 'minutes' | 'hours';

export interface Interval {
  n: number;
  unit: Unit;
}

export interface TimeForm {
  mode: TimeMode;
  times: string[];
  from: string;
  to: string;
  /** Used by "every N" both all day and between two times. */
  interval: Interval;
}

export const toMinutes = (i: Interval): number => (i.unit === 'hours' ? i.n * 60 : i.n);

export const toInterval = (minutes: number): Interval =>
  minutes % 60 === 0 ? { n: minutes / 60, unit: 'hours' } : { n: minutes, unit: 'minutes' };

/** The same interval in another unit (whole hours, at least one). */
export const withUnit = (i: Interval, unit: Unit): Interval =>
  i.unit === unit
    ? i
    : { unit, n: unit === 'minutes' ? i.n * 60 : Math.max(1, Math.round(i.n / 60)) };

export function timeForm(w?: Timetable): TimeForm {
  const form: TimeForm = {
    mode: 'times',
    times: ['07:00'],
    from: '09:00',
    to: '18:00',
    interval: { n: 1, unit: 'hours' },
  };
  if (!w) return form;
  if ('from' in w) return { ...form, mode: 'between', from: w.from, to: w.to, interval: toInterval(w.minutes) };
  if ('minutes' in w) return { ...form, interval: toInterval(w.minutes) };
  return { ...form, times: 'times' in w ? [...w.times] : [w.time] };
}

/** One time is sent as `time`, as schedules saved before had it. */
export function atOf(f: TimeForm): At {
  if (f.mode === 'between') return { from: f.from, to: f.to, minutes: toMinutes(f.interval) };
  const times = [...new Set(f.times)].sort();
  return times.length === 1 ? { time: times[0] } : { times };
}
