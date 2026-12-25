// The design check: likely mistakes in how a pipeline or workflow is put
// together, found by the server without running it.

import { i18n } from './i18n.svelte';
import { call, json, type Finding, type Pipeline } from './pipeline';

export const checkDesign = (p: Pipeline) => call<Finding[]>('/api/pipeline/design', json(p));

/** The finding in the page's language. */
export function findingText(f: Finding): string {
  const key = `dc.${f.code}`;
  if (!i18n.has(key)) return f.message;
  const names = { fail: i18n.t('st.fail'), join: i18n.t('act.join') };
  const params = Object.entries(f.params).map(([k, v]) => [k, v.replaceAll('`', '')]);
  return i18n.t(key, { ...names, ...Object.fromEntries(params) });
}
