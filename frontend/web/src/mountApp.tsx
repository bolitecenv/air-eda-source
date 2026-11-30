import React from 'react';
import { createRoot } from 'react-dom/client';
import { installRevisionObserver } from './common/revisionSync';
import './styles/index.css';

export function mountApp(app: React.ReactNode) {
  installRevisionObserver();
  createRoot(document.getElementById('root')!).render(<React.StrictMode>{app}</React.StrictMode>);
}
