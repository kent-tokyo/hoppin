import { describe, expect, it } from 'vitest';
import { fraction, parseHopOutputReport, parseHopReport } from './hopReport';

const report = (files: unknown[], unreadable: unknown[] = []) => JSON.stringify({ files, unreadable });

describe('Hop report', () => {
  it('counts unreadable files in all-file and warning-free denominators', () => {
    const result = parseHopReport(report([{ path: 'ok.hpl', status: 'ready' }], [{ path: 'bad.hpl', error: 'bad XML' }]));
    expect(result).toMatchObject({ total: 2, parsed: 1, ready: 1, warningFree: 1 });
    expect(fraction(result.ready, result.total)).toBe(.5);
    expect(fraction(result.ready, result.parsed)).toBe(1);
    expect(fraction(0, 0)).toBeNull();
  });
  it('counts impact by unique file and retains unknown warnings', () => {
    const result = parseHopReport(report([
      { path: 'a', status: 'ready_with_warnings', warning_details: [{ impact: 'data', code: 'a', message: 'one' }, { impact: 'data', code: 'b', message: 'two' }, { impact: 'new_category', code: 'c', message: 'unknown' }] },
      { path: 'b', status: 'ready_with_warnings', status_notes: ['legacy warning'] },
      { path: 'c', status: 'partial', status_notes: ['unsupported setting'] },
    ]));
    expect(result.impactFiles).toEqual({ data: 1, information_loss: 0, display: 0, review: 2 });
    expect(result.files[1].warnings[0].message).toBe('legacy warning');
    expect(result.files[2].reasons).toEqual(['unsupported setting']);
  });
  it('keeps warnings missing from an incomplete classified list', () => {
    const result = parseHopReport(report([{ path: 'a', status: 'ready_with_warnings', warnings: ['missing'], warning_details: [] }]));
    expect(result.files[0].warnings).toEqual([{ impact: 'review', code: 'unclassified', message: 'missing' }]);
    expect(result.impactFiles.review).toBe(1);
  });
  it('rejects malformed data and duplicate or unknown paths/statuses', () => {
    expect(() => parseHopReport('{}')).toThrow();
    expect(() => parseHopReport(report([{ path: 'a', status: 'unknown' }]))).toThrow();
    expect(() => parseHopReport(report([{ path: 'a', status: 'ready' }], [{ path: 'a', error: 'bad' }]))).toThrow();
    expect(() => parseHopReport(report([{ path: 'a', status: 'ready', warning_details: [{ impact: 'data' }] }]))).toThrow();
  });
  it('keeps fixed output cases separate and counts unrun cases in the denominator', () => {
    const r = parseHopOutputReport(JSON.stringify({ total: 3, results: [{ path: 'a', status: 'matched' }, { path: 'b', status: 'failed' }, { path: 'c', status: 'not_run' }] }));
    expect(r).toEqual({ cohort: null, total: 3, matched: 1, failed: 1, notRun: 1, issues: [{ path: 'b', status: 'failed', details: [] }, { path: 'c', status: 'not_run', details: [] }] });
    expect(fraction(r.matched, r.total)).toBe(1 / 3);
    expect(fraction(r.matched, r.matched + r.failed)).toBe(1 / 2);
    expect(() => parseHopOutputReport(JSON.stringify({ total: 4, results: [{ path: 'a', status: 'matched' }] }))).toThrow();
    expect(() => parseHopOutputReport(JSON.stringify({ total: 1, results: [{ path: 'a', status: 'unknown' }] }))).toThrow();
    const details = parseHopOutputReport(JSON.stringify({ total: 1, results: [{ path: 'case', status: 'not_run', reason: 'missing input' }] }));
    expect(details.issues[0].details).toEqual(['missing input']);
  });
});
