import { describe, expect, it } from 'vitest';
import { atOf, timeForm, toInterval, withUnit } from './scheduleTime';

describe('schedule times', () => {
  it('reads and writes each shape', () => {
    for (const when of [
      { every: 'day', time: '07:30' },
      { every: 'day', times: ['09:00', '13:00'] },
      { every: 'day', from: '09:00', to: '18:00', minutes: 120 },
    ] as const) {
      const { every, ...at } = when;
      expect(atOf(timeForm({ every, ...at } as never))).toEqual(at);
    }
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
});
