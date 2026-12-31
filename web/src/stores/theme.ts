import { defineStore } from 'pinia';
import { ref } from 'vue';

export type MopTheme = 'dark' | 'light';

const STORAGE_KEY = 'mop.theme';

function initialTheme(): MopTheme {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored === 'light' || stored === 'dark') return stored;
  } catch {
    // Storage can be unavailable in private or restricted contexts.
  }
  return 'dark';
}

export const useThemeStore = defineStore('theme', () => {
  const theme = ref<MopTheme>(initialTheme());

  function apply() {
    const root = document.documentElement;
    root.dataset.theme = theme.value;
    root.style.colorScheme = theme.value;
    const meta = document.querySelector('meta[name="theme-color"]');
    if (meta) {
      meta.setAttribute('content', theme.value === 'light' ? '#ffffff' : '#171b18');
    }
  }

  function setTheme(next: MopTheme) {
    theme.value = next;
    try {
      localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // Ignore storage failures; the theme still applies for this session.
    }
    apply();
    window.dispatchEvent(new CustomEvent('mop:theme', { detail: { theme: next } }));
  }

  function toggle() {
    setTheme(theme.value === 'dark' ? 'light' : 'dark');
  }

  apply();

  return { theme, apply, setTheme, toggle };
});
