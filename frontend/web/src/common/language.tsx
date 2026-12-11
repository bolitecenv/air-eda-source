import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from 'react';

export type Language = 'ja' | 'en';
const storageKey = 'air-eda.language';

function storedLanguage(): Language {
  try {
    return localStorage.getItem(storageKey) === 'en' ? 'en' : 'ja';
  } catch {
    return 'ja';
  }
}

const LanguageContext = createContext({ language: 'ja' as Language, setLanguage: (_language: Language) => {} });

export function LanguageProvider({ children }: { children: ReactNode }) {
  const [language, setCurrentLanguage] = useState(storedLanguage);
  useEffect(() => {
    document.documentElement.lang = language;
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
  return useCallback((ja: string, en: string) => language === 'en' ? en : ja, [language]);
}

export function useLocalizedMessage(initial: string | readonly [string, string] = '') {
  const text = useText();
  const [message, setMessage] = useState(initial);
  return [typeof message === 'string' ? message : text(...message), setMessage] as const;
}

export function LanguageSelect() {
  const { language, setLanguage } = useContext(LanguageContext);
  return <label className="display-language-select">
    <span>{language === 'en' ? 'Display language' : '表示言語'}</span>
    <select value={language} onChange={(event) => setLanguage(event.target.value === 'en' ? 'en' : 'ja')}>
      <option value="ja" lang="ja">日本語</option>
      <option value="en" lang="en">English</option>
    </select>
  </label>;
}
