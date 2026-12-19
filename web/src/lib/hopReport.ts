/** Validate a Hop analysis report and calculate rates from its file records. */
export const STATUSES = ['ready', 'ready_with_warnings', 'partial', 'planned', 'unsupported', 'unreadable'] as const;
export type HopStatus = (typeof STATUSES)[number];
export const IMPACTS = ['data', 'information_loss', 'display', 'review'] as const;
export type WarningImpact = (typeof IMPACTS)[number];
export interface HopWarning { impact: WarningImpact; code: string; message: string }
export interface HopFile {
  path: string;
  status: HopStatus;
  warnings: HopWarning[];
  reasons: string[];
}
export interface HopReport {
  files: HopFile[];
  total: number;
  parsed: number;
  ready: number;
  warningFree: number;
  counts: Record<HopStatus, number>;
  impactFiles: Record<WarningImpact, number>;
}

const object = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value);

function strings(value: unknown): string[] {
  if (value === undefined) return [];
  if (!Array.isArray(value) || value.some((s) => typeof s !== 'string')) throw new Error('invalid report');
  return value;
}

export function parseHopReport(source: string): HopReport {
  const raw: unknown = JSON.parse(source);
  if (!object(raw) || !Array.isArray(raw.files) || !Array.isArray(raw.unreadable)) throw new Error('invalid report');
  const files: HopFile[] = [];
  const paths = new Set<string>();
  for (const entry of raw.files) {
    if (!object(entry) || typeof entry.path !== 'string' || !entry.path || typeof entry.status !== 'string'
      || !(STATUSES as readonly string[]).includes(entry.status) || entry.status === 'unreadable' || paths.has(entry.path)) {
      throw new Error('invalid report');
    }
    paths.add(entry.path);
    const status = entry.status as HopStatus;
    const notes = strings(entry.status_notes);
    const warnings = strings(entry.warnings);
    let details: HopWarning[];
    if (entry.warning_details === undefined) {
      // Older reports did not classify warnings. Never infer their impact.
      details = [...(status === 'ready_with_warnings' ? notes : []), ...warnings]
        .map((message) => ({ impact: 'review', code: 'unclassified', message }));
    } else {
      if (!Array.isArray(entry.warning_details)) throw new Error('invalid report');
      details = entry.warning_details.map((detail: unknown) => {
        if (!object(detail) || typeof detail.impact !== 'string' || typeof detail.message !== 'string' || typeof detail.code !== 'string') throw new Error('invalid report');
        return { impact: (IMPACTS as readonly string[]).includes(detail.impact) ? detail.impact as WarningImpact : 'review', code: detail.code, message: detail.message };
      });
      // Preserve warnings omitted from a classified list, without guessing
      // their impact or counting the same message twice.
      const represented = new Set(details.map((detail) => detail.message));
      for (const message of [...(status === 'ready_with_warnings' ? notes : []), ...warnings]) {
        if (!represented.has(message)) {
          details.push({ impact: 'review', code: 'unclassified', message });
          represented.add(message);
        }
      }
    }
    // A warning-bearing status must not appear as having no warnings just
    // because an old or incomplete report omitted the details.
    if (status === 'ready_with_warnings' && details.length === 0) details.push({ impact: 'review', code: 'unclassified', message: '' });
    files.push({ path: entry.path, status, warnings: details, reasons: status === 'ready_with_warnings' ? [] : [...notes, ...strings(entry.needs)] });
  }
  for (const entry of raw.unreadable) {
    if (!object(entry) || typeof entry.path !== 'string' || !entry.path || typeof entry.error !== 'string' || paths.has(entry.path)) throw new Error('invalid report');
    paths.add(entry.path);
    files.push({ path: entry.path, status: 'unreadable', warnings: [], reasons: [entry.error] });
  }
  const counts = Object.fromEntries(STATUSES.map((status) => [status, 0])) as Record<HopStatus, number>;
  const impactFiles = Object.fromEntries(IMPACTS.map((impact) => [impact, 0])) as Record<WarningImpact, number>;
  for (const file of files) {
    counts[file.status]++;
    for (const impact of new Set(file.warnings.map((warning) => warning.impact))) impactFiles[impact]++;
  }
  return { files, total: files.length, parsed: raw.files.length, ready: counts.ready + counts.ready_with_warnings, warningFree: counts.ready, counts, impactFiles };
}

/** null means there is no denominator; it is not 0%. */
export function fraction(numerator: number, denominator: number): number | null {
  return denominator === 0 ? null : numerator / denominator;
}

/** Fixed output-test cases are a different population from imported files. */
export function parseHopOutputReport(source: string): { cohort: string | null; total: number; matched: number; failed: number; notRun: number; issues: { path: string; status: 'failed' | 'not_run'; details: string[] }[] } {
  const raw: unknown = JSON.parse(source);
  if (!object(raw) || !Array.isArray(raw.results) || !Number.isSafeInteger(raw.total) || raw.total !== raw.results.length) throw new Error('invalid output report');
  const paths = new Set<string>();
  let matched = 0;
  let failed = 0;
  let notRun = 0;
  const issues: { path: string; status: 'failed' | 'not_run'; details: string[] }[] = [];
  for (const entry of raw.results) {
    if (!object(entry) || typeof entry.path !== 'string' || !entry.path || paths.has(entry.path)) throw new Error('invalid output report');
    paths.add(entry.path);
    if (entry.status === 'matched') matched++;
    else if (entry.status === 'failed' || entry.status === 'not_run') {
      if (entry.status === 'failed') failed++;
      else notRun++;
      const details = [entry.reason, entry.output, entry.error].filter((value) => value !== undefined && value !== '');
      if (details.some((value) => typeof value !== 'string')) throw new Error('invalid output report');
      issues.push({ path: entry.path, status: entry.status, details: details as string[] });
    }
    else throw new Error('invalid output report');
  }
  if (raw.cohort !== undefined && typeof raw.cohort !== 'string') throw new Error('invalid output report');
  return { cohort: typeof raw.cohort === 'string' ? raw.cohort : null, total: raw.results.length, matched, failed, notRun, issues };
}
