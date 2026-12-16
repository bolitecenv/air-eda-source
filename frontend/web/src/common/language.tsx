import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from 'react';

import { errorText, locales, translate, type Language } from './messages';
export type { Language } from './messages';
function isLanguage(value: string | null): value is Language {
  return value !== null && Object.prototype.hasOwnProperty.call(locales, value);
}
const storageKey = 'air-eda.language';

function storedLanguage(): Language {
  try {
    const value = localStorage.getItem(storageKey);
    return isLanguage(value) ? value : 'ja';
  } catch {
    return 'ja';
  }
}

const LanguageContext = createContext({ language: 'ja' as Language, setLanguage: (_language: Language) => {} });

export function LanguageProvider({ children, initial }: { children: ReactNode; initial?: Language }) {
  const [language, setCurrentLanguage] = useState(() => initial ?? storedLanguage());
  useEffect(() => {
    document.documentElement.lang = language;
    void window.airDesktop?.displayLanguage?.(language).catch(console.warn);
  }, [language]);
  useEffect(() => {
    const onStorage = (event: StorageEvent) => {
      if (event.key === storageKey || event.key === null) setCurrentLanguage(storedLanguage());
    };
    window.addEventListener('storage', onStorage);
    return () => window.removeEventListener('storage', onStorage);
  }, []);
  const setLanguage = useCallback((next: Language) => {
    setCurrentLanguage(next);
    try {
      localStorage.setItem(storageKey, next);
    } catch {
      // The setting still applies for this session when storage is unavailable.
    }
  }, []);
  return <LanguageContext.Provider value={{ language, setLanguage }}>{children}</LanguageContext.Provider>;
}

export function useLanguage(): Language {
  return useContext(LanguageContext).language;
}

export function useText() {
  const { language } = useContext(LanguageContext);
  return useCallback((ja: string, en: string) => (language === 'ja' ? ja : en), [language]);
}

export type LocalizedMessage = string | Record<Language, string>;
export function useLocalizedMessage(initial: LocalizedMessage | readonly [string, string] = '') {
  const language = useLanguage();
  const [message, setMessage] = useState(initial);
  return [
    typeof message === 'string'
      ? message
      : 'ja' in message
        ? message[language]
        : message[language === 'ja' ? 0 : 1],
    setMessage,
  ] as const;
}

export function useErrorText() {
  const language = useLanguage();
  return useCallback((message: string) => errorText(language, message), [language]);
}

export function LanguageSelect() {
  const { language, setLanguage } = useContext(LanguageContext);
  return (
    <label className="display-language-select">
      <span>{translate(language, 'language')}</span>
      <select
        value={language}
        onChange={(event) => {
          if (isLanguage(event.target.value)) setLanguage(event.target.value);
        }}
      >
        {Object.entries(locales).map(([code, name]) => (
          <option key={code} value={code} lang={code}>
            {name}
          </option>
        ))}
      </select>
    </label>
  );
}
