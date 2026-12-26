import { i18n } from './i18n.svelte';
import type { RunAnswer } from './pipeline';

/** Names what runs, or ran, in the browser's tab, for someone on another tab. */
export function tabTitle(name: string, running: boolean, answer: RunAnswer | null | undefined): string {
  const t = i18n.t;
  const state = running
    ? t('pe.running')
    : !answer
      ? ''
      : answer.cancelled
        ? t('pe.state.cancelled')
        : answer.problem
          ? t('pe.history.failed')
          : t('pe.history.ok');
  return [state, name, 'Hoppin'].filter(Boolean).join(' · ');
}
