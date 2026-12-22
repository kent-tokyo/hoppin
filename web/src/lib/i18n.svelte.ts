// UI strings in the five languages Hoppin supports.
// Japanese and Traditional Chinese quote with 「」, Simplified Chinese with “”,
// Korean uses Latin punctuation.

import en, { type Dict } from './i18n/en';
import ja from './i18n/ja';
import ko from './i18n/ko';
import zhHans from './i18n/zh-Hans';
import zhHant from './i18n/zh-Hant';

export const LOCALES = ['ja', 'en', 'zh-Hans', 'zh-Hant', 'ko'] as const;
export type Locale = (typeof LOCALES)[number];

export const LOCALE_NAMES: Record<Locale, string> = {
  ja: '日本語',
  en: 'English',
  'zh-Hans': '简体中文',
  'zh-Hant': '繁體中文',
  ko: '한국어',
};

const DICTS: Record<Locale, Dict> = { en, ja, 'zh-Hans': zhHans, 'zh-Hant': zhHant, ko };

/** Search the actual labels in every supported locale without changing the UI language.
 * Workflow-specific action labels take precedence over pipeline labels, just
 * as they do when rendering the palette. Missing labels use the type name. */
export function stepSearchLabels(type: string, kind: 'pipeline' | 'workflow'): string[] {
  const action = `act.${type}`;
  const key = kind === 'workflow' && action in en ? action : `st.${type}`;
  const fallback = (en as Record<string, string>)[key] ?? type;
  return LOCALES.map(locale => (DICTS[locale] as Record<string, string>)[key] ?? fallback);
}

const STORAGE_KEY = 'hoppin.locale';

/** Picks the saved locale, else the browser's, else Japanese. */
export function initialLocale(): Locale {
  const saved = typeof localStorage !== 'undefined' ? localStorage.getItem(STORAGE_KEY) : null;
  if (saved && (LOCALES as readonly string[]).includes(saved)) return saved as Locale;
  const langs = typeof navigator !== 'undefined' ? navigator.languages ?? [navigator.language] : [];
  for (const l of langs) {
    const tag = l.toLowerCase();
    if (tag.startsWith('ja')) return 'ja';
    if (tag.startsWith('ko')) return 'ko';
    if (tag === 'zh-tw' || tag === 'zh-hk' || tag === 'zh-mo' || tag.startsWith('zh-hant')) return 'zh-Hant';
    if (tag.startsWith('zh')) return 'zh-Hans';
    if (tag.startsWith('en')) return 'en';
  }
  return 'ja';
}

class I18n {
  locale = $state<Locale>(initialLocale());

  set(l: Locale) {
    this.locale = l;
    try {
      localStorage.setItem(STORAGE_KEY, l);
    } catch {
      // Private mode: the choice lasts for this page only.
    }
  }

  /** Translates `key`, filling `{name}` placeholders. Unknown keys fall back to English, then to the key. */
  t = (key: string, params: Record<string, string | number> = {}): string => {
    const dict = DICTS[this.locale] as Record<string, string>;
    const s = dict[key] ?? (en as Record<string, string>)[key] ?? key;
    return s.replace(/\{(\w+)\}/g, (m, k: string) => (k in params ? String(params[k]) : m));
  };

  /** Whether `key` exists, for messages from the server that may or may not be known. */
  has(key: string): boolean {
    return key in en;
  }

  number(n: number): string {
    return new Intl.NumberFormat(this.locale).format(n);
  }
}

export const i18n = new I18n();

// Keep every dictionary complete: a missing key fails `npm run check`.
export const _complete: Record<Locale, Dict> = DICTS;
