import { useEffect, useState } from 'react';
import { DesktopUpdates } from './DesktopUpdates';
import { mountApp } from '../mountApp';
import { ProjectApp } from '../ProjectApp';
import { LocalDashboard } from './LocalDashboard';
import { importProject } from '../common/projectTransfer';
import type { HomeTheme } from './cloudWorkspace';

function DesktopShell() {
  const [theme, setTheme] = useState<HomeTheme>('porcelain');
  const [toast, setToast] = useState('');

  useEffect(() => {
    const desktop = window.airDesktop;
    if (!desktop) return;
    let active = true;
    let toastTimer: number | undefined;
    const showToast = (msg: string) => {
      setToast(msg);
      window.clearTimeout(toastTimer);
      toastTimer = window.setTimeout(() => setToast(''), 3200);
    };

    void desktop.homeTheme?.().then((stored) => {
      if (active) setTheme(stored === 'graphite' ? 'graphite' : 'porcelain');
    }).catch(() => {});

    const offTheme = desktop.onHomeThemeChange?.((next) => setTheme(next === 'graphite' ? 'graphite' : 'porcelain'));
    const offToast = desktop.onToast?.((msg) => showToast(msg));
    const offMenu = desktop.onMenuAction?.((action) => {
      if (action === 'new-project') {
        if (new URLSearchParams(window.location.search).get('project')) {
          window.dispatchEvent(new CustomEvent('air-desktop:exit-project'));
          window.setTimeout(() => window.dispatchEvent(new CustomEvent('air-desktop:new-project')), 80);
        } else {
          window.dispatchEvent(new CustomEvent('air-desktop:new-project'));
        }
      } else if (action === 'zoom-in') {
        window.dispatchEvent(new CustomEvent('air-desktop:zoom', { detail: 'in' }));
      } else if (action === 'zoom-out') {
        window.dispatchEvent(new CustomEvent('air-desktop:zoom', { detail: 'out' }));
      } else if (action === 'zoom-fit') {
        window.dispatchEvent(new CustomEvent('air-desktop:zoom', { detail: 'fit' }));
      }
    });
    const offZip = desktop.onOpenZip?.((payload) => {
      void (async () => {
        try {
          const file = new File([new Uint8Array(payload.bytes)], payload.name, { type: 'application/zip' });
          const importedId = await importProject(file, crypto.randomUUID());
          window.dispatchEvent(new CustomEvent('air-desktop:open-project', { detail: importedId }));
          showToast(`${payload.name} をインポートしました`);
        } catch (err) {
          showToast((err as Error).message || 'ZIP のインポートに失敗しました');
        }
      })();
    });

    return () => {
      active = false;
      window.clearTimeout(toastTimer);
      offTheme?.();
      offToast?.();
      offMenu?.();
      offZip?.();
    };
  }, []);

  return (
    <div className="desktop-window" data-home-theme={theme}>
      <DesktopUpdates />
      <ProjectApp Dashboard={LocalDashboard} />
      {toast ? <div className="desktop-toast" role="status">{toast}</div> : null}
    </div>
  );
}

mountApp(window.airDesktop ? <DesktopShell /> : <ProjectApp Dashboard={LocalDashboard} />);
