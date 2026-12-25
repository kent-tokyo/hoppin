// A schedule: what the form holds, what the server takes, and the cron
// expression that says the same.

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

/** The days and times of the form. */
export interface Rule {
  every: Timetable['every'];
  /** Days of the week (1 Monday … 7 Sunday). */
  days: number[];
  /** A month: by date, or by the nth weekday. */
  monthBy: 'date' | 'weekday';
  /** Days of the month; 31 is its last day. */
  monthDays: number[];
  /** 1 to 5, or -1 for the last. */
  week: number;
  weekday: number;
  months: number[];
  expr: string;
  at: TimeForm;
}

export const ALL_MONTHS = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
export const DEFAULT_CRON = '0 9 * * 1-5';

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
  if (!w || w.every === 'cron') return form;
  if ('from' in w) return { ...form, mode: 'between', from: w.from, to: w.to, interval: toInterval(w.minutes) };
  if ('minutes' in w) return { ...form, interval: toInterval(w.minutes) };
  return { ...form, times: 'times' in w ? [...w.times] : [w.time] };
}

export function ruleOf(w?: Timetable): Rule {
  const rule: Rule = {
    every: w?.every ?? 'day',
    days: [1, 2, 3, 4, 5],
    monthBy: 'date',
    monthDays: [1],
    week: 1,
    weekday: 1,
    months: [...ALL_MONTHS],
    expr: DEFAULT_CRON,
    at: timeForm(w),
  };
  if (w?.every === 'week') rule.days = [...w.days];
  if (w?.every === 'cron') rule.expr = w.expr;
  if (w?.every === 'month') {
    if (w.months?.length) rule.months = [...w.months];
    if (w.week !== undefined && w.weekday !== undefined) {
      Object.assign(rule, { monthBy: 'weekday', week: w.week, weekday: w.weekday });
    } else {
      rule.monthDays = w.days ? [...w.days] : [w.day ?? 1];
    }
  }
  return rule;
}

/** One time is sent as `time`, as schedules saved before had it. */
export function atOf(f: TimeForm): At {
  if (f.mode === 'between') return { from: f.from, to: f.to, minutes: toMinutes(f.interval) };
  const times = [...new Set(f.times)].sort();
  return times.length === 1 ? { time: times[0] } : { times };
}

const sorted = (all: number[]): number[] => [...new Set(all)].sort((a, b) => a - b);

export function timetableOf(r: Rule): Timetable {
  switch (r.every) {
    case 'minutes':
      return { every: r.every, minutes: toMinutes(r.at.interval) };
    case 'cron':
      return { every: r.every, expr: r.expr.trim() };
    case 'day':
      return { every: r.every, ...atOf(r.at) };
    case 'week':
      return { every: r.every, days: sorted(r.days), ...atOf(r.at) };
    case 'month': {
      const days = sorted(r.monthDays);
      const on =
        r.monthBy === 'weekday'
          ? { week: r.week, weekday: r.weekday }
          : days.length === 1
            ? { day: days[0] }
            : { days };
      const months = sorted(r.months);
      return { every: r.every, ...on, ...(months.length < 12 ? { months } : {}), ...atOf(r.at) };
    }
  }
}

const minuteOf = (t: string): number => {
  const [h, m] = t.split(':').map(Number);
  return h * 60 + m;
};

/** `values` (in order) as a cron field over `min`…`max`. */
function field(values: number[], min: number, max: number): string {
  if (values.length === max - min + 1) return '*';
  const [first, second] = values;
  const last = values[values.length - 1];
  const step = second - first;
  if (values.length < 3 || values.some((v, i) => v !== first + i * step)) return values.join(',');
  if (first === min && last + step > max && step > 1) return `*/${step}`;
  return step === 1 ? `${first}-${last}` : `${first}-${last}/${step}`;
}

/** The cron expression for the same starts; null when one cannot say it. */
export function toCron(w: Timetable): string | null {
  if (w.every === 'cron') return w.expr;
  if (w.every === 'minutes') {
    const m = w.minutes;
    if (m < 60) return 60 % m === 0 ? `*/${m} * * * *` : null;
    if (m === 60) return '0 * * * *';
    if (m === 1440) return '0 0 * * *';
    return m % 60 === 0 && 24 % (m / 60) === 0 ? `0 */${m / 60} * * *` : null;
  }

  let starts: number[];
  if ('from' in w) {
    const from = minuteOf(w.from);
    let to = minuteOf(w.to);
    if (to < from) {
      // Past midnight belongs to the day before: only the same every day.
      if (w.every !== 'day') return null;
      to += 1440;
    }
    if (!(w.minutes > 0)) return null;
    starts = [];
    for (let m = from; m <= to; m += w.minutes) starts.push(m % 1440);
  } else {
    starts = ('times' in w ? w.times : [w.time]).map(minuteOf);
  }
  starts = sorted(starts);
  if (starts.some(Number.isNaN)) return null;
  // One expression says every chosen minute of every chosen hour.
  const hours = sorted(starts.map((m) => Math.floor(m / 60)));
  const minutes = sorted(starts.map((m) => m % 60));
  if (!starts.length || hours.length * minutes.length !== starts.length) return null;
  const time = `${field(minutes, 0, 59)} ${field(hours, 0, 23)}`;

  if (w.every === 'day') return `${time} * * *`;
  if (w.every === 'week') return w.days.length ? `${time} * * ${field(w.days, 1, 7)}` : null;
  const months = w.months?.length ? field(w.months, 1, 12) : '*';
  if (w.week !== undefined && w.weekday !== undefined) {
    const d = w.weekday % 7;
    return `${time} * ${months} ${d}${w.week < 0 ? 'L' : `#${w.week}`}`;
  }
  const days = w.days ?? [w.day ?? 1];
  // A shorter month starts on its last day; cron would skip it.
  if (!days.length || days.some((d) => d === 29 || d === 30)) return null;
  const dom = days.map((d) => (d === 31 ? 'L' : String(d))).join(',');
  return `${time} ${dom} ${months} *`;
}
