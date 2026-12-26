import { ApiError } from '../api';
import { i18n } from '../i18n.svelte';

/** The message to show for a failed request. */
export function failure(e: unknown): string {
  if (e instanceof ApiError && e.code === 'proposed') return i18n.t('approval.sent');
  if (e instanceof ApiError && e.code === 'changed') return i18n.t('error.changed');
  return e instanceof ApiError && e.offline ? i18n.t('error.server') : String(e);
}
