// Starting points for new pipelines and workflows, in the page's language.
import { arrange, tomlString, type Pipeline, type Step } from './pipeline';

export const TEMPLATE_IDS = ['clean', 'excelDb', 'summary', 'join', 'dbCopy', 'monthly'] as const;
export type TemplateId = (typeof TEMPLATE_IDS)[number];

type T = (key: string, params?: Record<string, string | number>) => string;

const q = tomlString;
const list = (xs: string[]) => `[${xs.map(q).join(', ')}]`;
const table = (xs: [string, string][]) => `{ ${xs.map(([k, v]) => `${q(k)} = ${q(v)}`).join(', ')} }`;
/** A column name in an expression: quoted with backquotes when needed. */
const col = (c: string) => (/^[\p{L}_][\p{L}\p{N}_]*$/u.test(c) ? c : `\`${c}\``);

function step(name: string, type: string, fields: [string, string][]): Step {
  return { name, type, fields: fields.map(([key, value]) => ({ key, value })) };
}

function chain(p: Omit<Pipeline, 'hops' | 'layout'>, when: 'rows' | 'success'): Pipeline {
  const hops = p.steps.slice(1).map((s, i) => ({ from: p.steps[i].name, to: s.name, when }));
  const out: Pipeline = { ...p, hops, layout: {} };
  out.layout = arrange(out);
  return out;
}

/** The pipeline or workflow a template starts with. */
export function template(id: TemplateId, t: T): Pipeline {
  const s = (k: string) => t(`tpl.step.${k}`);
  const c = (k: string) => t(`tpl.col.${k}`);
  const base = { description: null, parameters: [] as [string, string][] };
  switch (id) {
    case 'clean':
      return chain(
        {
          ...base,
          kind: 'pipeline',
          name: t('tpl.clean'),
          steps: [
            step(s('read'), 'csv-input', [['file', q('input.csv')]]),
            step(s('filter'), 'filter', [['condition', q(`${col(c('amount'))} > 0`)]]),
            step(s('select'), 'select', [['columns', list([c('store'), c('month'), c('amount')])]]),
            step(s('write'), 'csv-output', [['file', q('output.csv')]]),
          ],
        },
        'rows',
      );
    case 'excelDb':
      return chain(
        {
          ...base,
          kind: 'pipeline',
          name: t('tpl.excelDb'),
          parameters: [['DB_URL', 'postgres://app:${DB_PASSWORD}@localhost/sales']],
          steps: [
            step(s('read'), 'excel-input', [['file', q('input.xlsx')]]),
            step(s('cast'), 'cast', [['columns', table([[c('amount'), 'decimal(12,2)']])]]),
            step(s('load'), 'db-output', [
              ['url', q('${DB_URL}')],
              ['table', q('sales')],
            ]),
          ],
        },
        'rows',
      );
    case 'summary':
      return chain(
        {
          ...base,
          kind: 'pipeline',
          name: t('tpl.summary'),
          steps: [
            step(s('read'), 'csv-input', [['file', q('input.csv')]]),
            step(s('sum'), 'group-by', [
              ['group', list([c('store'), c('month')])],
              [
                'aggregates',
                table([
                  [c('amount'), `sum(${col(c('amount'))})`],
                  [c('count'), 'count()'],
                ]),
              ],
            ]),
            step(s('write'), 'excel-output', [['file', q('summary.xlsx')]]),
          ],
        },
        'rows',
      );
    case 'join': {
      const p: Pipeline = {
        ...base,
        kind: 'pipeline',
        name: t('tpl.join'),
        steps: [
          step(s('orders'), 'csv-input', [['file', q('orders.csv')]]),
          step(s('products'), 'csv-input', [['file', q('products.csv')]]),
          step(s('join'), 'join', [
            ['left', q(s('orders'))],
            ['right', q(s('products'))],
            ['keys', list([c('code')])],
            ['how', q('left')],
          ]),
          step(s('write'), 'csv-output', [['file', q('joined.csv')]]),
        ],
        hops: [
          { from: s('orders'), to: s('join'), when: 'rows' },
          { from: s('products'), to: s('join'), when: 'rows' },
          { from: s('join'), to: s('write'), when: 'rows' },
        ],
        layout: {},
      };
      p.layout = arrange(p);
      return p;
    }
    case 'dbCopy':
      return chain(
        {
          ...base,
          kind: 'pipeline',
          name: t('tpl.dbCopy'),
          parameters: [
            ['SOURCE_URL', 'mysql://app:${SOURCE_PASSWORD}@localhost/shop'],
            ['TARGET_URL', 'postgres://app:${TARGET_PASSWORD}@localhost/dwh'],
          ],
          steps: [
            step(s('read'), 'db-input', [
              ['url', q('${SOURCE_URL}')],
              ['table', q('sales')],
            ]),
            step(s('load'), 'db-output', [
              ['url', q('${TARGET_URL}')],
              ['table', q('sales')],
              ['mode', q('upsert')],
            ]),
          ],
        },
        'rows',
      );
    case 'monthly': {
      const p: Pipeline = {
        ...base,
        kind: 'workflow',
        name: t('tpl.monthly'),
        parameters: [['WEBHOOK_URL', '']],
        steps: [
          step(s('run'), 'pipeline', [['file', q('monthly.hoppin.toml')]]),
          step(s('done'), 'log', [['text', q(t('tpl.doneText'))]]),
          step(s('notify'), 'notify', [
            ['url', q('${WEBHOOK_URL}')],
            ['text', q(t('tpl.failedText'))],
          ]),
        ],
        hops: [
          { from: s('run'), to: s('done'), when: 'success' },
          { from: s('run'), to: s('notify'), when: 'failure' },
        ],
        layout: {},
      };
      p.layout = arrange(p);
      return p;
    }
  }
}
