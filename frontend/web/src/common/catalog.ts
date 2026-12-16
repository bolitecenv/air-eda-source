import type { Language } from './messages';
import ja from '../locales/ja.json';
import en from '../locales/en.json';
import simplified from '../locales/zh-CN.json';
import traditional from '../locales/zh-TW.json';

const catalogs: Record<Language, Record<string, string>> = {
  ja,
  en,
  'zh-CN': simplified,
  'zh-TW': traditional,
};

export function hasText(key: string) {
  return Object.prototype.hasOwnProperty.call(ja, key);
}

export type TextLookup = (key: string, ...args: unknown[]) => string;

export function localText(language: Language, key: string, ...args: unknown[]): string {
  const dictionary = catalogs[language];
  // Runtime labels from library metadata can be supplied by an older server.
  if (!Object.prototype.hasOwnProperty.call(dictionary, key)) {
    const source = args[0];
    if (typeof source !== 'string') return key;
    return dictionary['meta.' + source] ?? (language === 'ja' ? key : source);
  }
  const text = dictionary[key];
  if (!args.length) return text;
  const values = typeof args[0] === 'function' ? args[0](language) : args;
  return text.replace(/\{(\d+)\}/g, (_, i) => String(values[Number(i)]));
}

export function localized(
  key: keyof typeof ja,
  values: (language: Language) => unknown[],
): Record<Language, string>;
export function localized(key: keyof typeof ja, ...args: unknown[]): Record<Language, string>;
export function localized(key: keyof typeof ja, ...args: unknown[]): Record<Language, string> {
  return {
    ja: localText('ja', key, ...args),
    en: localText('en', key, ...args),
    'zh-CN': localText('zh-CN', key, ...args),
    'zh-TW': localText('zh-TW', key, ...args),
  };
}
