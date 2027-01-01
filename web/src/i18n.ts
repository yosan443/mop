import { ref } from 'vue';
import { en } from './translations';

export type Locale = 'ja' | 'en';

const STORAGE_KEY = 'mop.locale';

function readStoredLocale(): Locale | null {
  try {
    const value = window.localStorage.getItem(STORAGE_KEY);
    if (value === 'ja' || value === 'en') return value;
  } catch {
    // Storage can be unavailable in hardened browser contexts.
  }
  return null;
}

function detectLocale(): Locale {
  const stored = readStoredLocale();
  if (stored) return stored;
  const languages = navigator.languages?.length ? navigator.languages : [navigator.language];
  return languages.some((lang) => lang?.toLowerCase().startsWith('ja')) ? 'ja' : 'en';
}

export const locale = ref<Locale>(typeof window === 'undefined' ? 'ja' : detectLocale());

export function applyLocaleToDocument(): void {
  if (typeof document === 'undefined') return;
  document.documentElement.lang = locale.value;
  const description = document.querySelector('meta[name="description"]');
  if (description) {
    description.setAttribute(
      'content',
      locale.value === 'ja'
        ? 'mop (master-of-process) - Linux サーバー管理コンソール'
        : 'mop (master-of-process) - Linux server management console',
    );
  }
}

export function initLocale(): void {
  applyLocaleToDocument();
}

export function setLocale(next: Locale): void {
  locale.value = next;
  try {
    window.localStorage.setItem(STORAGE_KEY, next);
  } catch {
    // Keep the in-memory selection when storage is unavailable.
  }
  applyLocaleToDocument();
}

export type TranslationParams = Record<string, string | number>;

export function interpolate(template: string, params?: TranslationParams): string {
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (match, key: string) =>
    Object.prototype.hasOwnProperty.call(params, key) ? String(params[key]) : match,
  );
}

// Every user-visible string provides its Japanese and English forms together.
// Keeping both next to the markup makes missing translations obvious in review
// and avoids a second, easily drifted key registry.
export function t(ja: string, en: string, params?: TranslationParams): string {
  return interpolate(locale.value === 'ja' ? ja : en, params);
}

export function tr(ja: string, params?: TranslationParams): string {
  const template = locale.value === 'ja' ? ja : en[ja] ?? ja;
  return interpolate(template, params);
}

export function localized<T>(ja: T, enValue: T): T {
  return locale.value === 'ja' ? ja : enValue;
}
