import { LanguageProvider, type Language } from './common/language';
import React from 'react';
import { createRoot } from 'react-dom/client';
import { installRevisionObserver } from './common/revisionSync';
import './styles/index.css';

export function mountApp(app: React.ReactNode) {
  installRevisionObserver();
  const root = createRoot(document.getElementById('root')!);
  const render = (initial?: Language) => root.render(
    <React.StrictMode><LanguageProvider initial={initial}>{app}</LanguageProvider></React.StrictMode>,
  );
  const getLanguage = window.airDesktop?.displayLanguage;
  if (getLanguage) void getLanguage().then(render, () => render());
  else render();
}
