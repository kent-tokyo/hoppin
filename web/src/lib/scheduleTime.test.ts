import { describe, expect, it } from 'vitest';
import type { Timetable } from './pipeline';
import { atOf, ruleOf, timeForm, timetableOf, toCron, toInterval, withUnit } from './scheduleTime';

describe('schedule times', () => {
  it('reads and writes each shape', () => {
    const all: Timetable[] = [
      { every: 'minutes', minutes: 90 },
      { every: 'day', time: '07:30' },
      { every: 'day', times: ['09:00', '13:00'] },
      { every: 'day', from: '09:00', to: '18:00', minutes: 120 },
      { every: 'week', days: [1, 5], time: '07:30' },
      { every: 'month', day: 31, time: '07:30' },
      { every: 'month', days: [5, 25], months: [4, 10], time: '07:30' },
      { every: 'month', week: -1, weekday: 5, time: '07:30' },
      { every: 'cron', expr: '0 9 * * 1-5' },
    ];
    for (const when of all) expect(timetableOf(ruleOf(when))).toEqual(when);
  });

  it('sorts times and drops repeats', () => {
    expect(atOf({ ...timeForm(), times: ['13:00', '09:00', '13:00'] })).toEqual({ times: ['09:00', '13:00'] });
  });

  it('shows whole hours as hours', () => {
    expect(toInterval(120)).toEqual({ n: 2, unit: 'hours' });
    expect(toInterval(90)).toEqual({ n: 90, unit: 'minutes' });
    expect(withUnit({ n: 90, unit: 'minutes' }, 'hours')).toEqual({ n: 2, unit: 'hours' });
    expect(withUnit({ n: 2, unit: 'hours' }, 'minutes')).toEqual({ n: 120, unit: 'minutes' });
  });

  it('writes the same starts as cron', () => {
    const cron: [Timetable, string | null][] = [
      [{ every: 'minutes', minutes: 15 }, '*/15 * * * *'],
      [{ every: 'minutes', minutes: 120 }, '0 */2 * * *'],
      [{ every: 'minutes', minutes: 45 }, null],
      [{ every: 'day', time: '07:30' }, '30 7 * * *'],
      [{ every: 'day', times: ['09:00', '17:00'] }, '0 9,17 * * *'],
      [{ every: 'day', times: ['09:00', '17:30'] }, null],
      [{ every: 'day', from: '09:00', to: '18:00', minutes: 60 }, '0 9-18 * * *'],
      [{ every: 'day', from: '09:00', to: '17:30', minutes: 30 }, '0,30 9-17 * * *'],
      [{ every: 'day', from: '09:00', to: '18:00', minutes: 30 }, null],
      [{ every: 'day', from: '22:00', to: '02:00', minutes: 120 }, '0 0,2,22 * * *'],
      [{ every: 'week', days: [1], from: '22:00', to: '02:00', minutes: 120 }, null],
      [{ every: 'week', days: [1, 2, 3, 4, 5], time: '07:00' }, '0 7 * * 1-5'],
      [{ every: 'month', day: 31, time: '06:00' }, '0 6 L * *'],
      [{ every: 'month', day: 30, time: '06:00' }, null],
      [{ every: 'month', days: [1, 15], months: [4, 10], time: '06:00' }, '0 6 1,15 4,10 *'],
      [{ every: 'month', week: 2, weekday: 1, time: '06:00' }, '0 6 * * 1#2'],
      [{ every: 'month', week: -1, weekday: 7, time: '06:00' }, '0 6 * * 0L'],
    ];
    for (const [when, expected] of cron) expect(toCron(when), JSON.stringify(when)).toBe(expected);
  });
});
