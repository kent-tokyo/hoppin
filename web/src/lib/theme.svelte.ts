// Light or dark: as the computer is set, unless chosen here.

export const THEMES = ['auto', 'light', 'dark'] as const;
export type Theme = (typeof THEMES)[number];

const KEY = 'hoppin.theme';
const system = window.matchMedia('(prefers-color-scheme: dark)');

function load(): Theme {
  const saved = localStorage.getItem(KEY) as Theme | null;
  return saved && THEMES.includes(saved) ? saved : 'auto';
}

class Appearance {
  theme = $state<Theme>(load());

  constructor() {
    system.addEventListener('change', () => this.apply());
    this.apply();
  }

  set(theme: Theme) {
    this.theme = theme;
    try {
      localStorage.setItem(KEY, theme);
    } catch {
      // Storage off: the choice lasts as long as the page.
    }
    this.apply();
  }

  private apply() {
    const dark = this.theme === 'dark' || (this.theme === 'auto' && system.matches);
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  }
}

export const appearance = new Appearance();
