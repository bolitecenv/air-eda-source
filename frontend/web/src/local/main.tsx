import { useEffect, useState } from 'react';
import { DesktopUpdates } from './DesktopUpdates';
import { mountApp } from '../mountApp';
import { ProjectApp } from '../ProjectApp';
import { LocalDashboard } from './LocalDashboard';
import { OpenProjectDialog } from './OpenProjectDialog';
import { importProject } from '../common/projectTransfer';
import { openProjectFolder } from './projectFolders';
import type { HomeTheme } from './cloudWorkspace';

function currentProjectId(): string | null {
  const id = new URLSearchParams(window.location.search).get('project');
  return id && id.trim() ? id.trim() : null;
}

function LocalAppShell({ isDesktop }: { isDesktop: boolean }) {
  const [theme, setTheme] = useState<HomeTheme>('porcelain');
  const [toast, setToast] = useState('');
  const [pickerOpen, setPickerOpen] = useState(false);

  useEffect(() => {
    const onOpenPicker = () => setPickerOpen(true);
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === 'o') {
        event.preventDefault();
        setPickerOpen(true);
      }
    };
    window.addEventListener('air-desktop:open-project-picker', onOpenPicker);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('air-desktop:open-project-picker', onOpenPicker);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, []);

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
        setPickerOpen(false);
        if (currentProjectId()) {
          window.dispatchEvent(new CustomEvent('air-desktop:exit-project'));
          window.setTimeout(() => window.dispatchEvent(new CustomEvent('air-desktop:new-project')), 80);
        } else {
          window.dispatchEvent(new CustomEvent('air-desktop:new-project'));
        }
      } else if (action === 'open-project') {
        setPickerOpen(true);
      } else if (action === 'go-home') {
        setPickerOpen(false);
        window.dispatchEvent(new CustomEvent('air-desktop:exit-project'));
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
          setPickerOpen(false);
          window.dispatchEvent(new CustomEvent('air-desktop:open-project', { detail: importedId }));
          showToast(`${payload.name} をインポートしました`);
        } catch (err) {
          showToast((err as Error).message || 'ZIP のインポートに失敗しました');
        }
      })();
    });

    const offFolder = desktop.onOpenFolder?.((folderPath) => {
      void (async () => {
        try {
          const opened = await openProjectFolder(folderPath);
          setPickerOpen(false);
          window.dispatchEvent(new CustomEvent('air-desktop:open-project', { detail: opened.id }));
          showToast(`${opened.name} を開きました`);
        } catch (err) {
          showToast((err as Error).message || 'フォルダを開けませんでした');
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
      offFolder?.();
    };
  }, []);

  const content = (
    <>
      {isDesktop ? <DesktopUpdates /> : null}
      <ProjectApp Dashboard={LocalDashboard} />
      {pickerOpen ? (
        <OpenProjectDialog
          currentProjectId={currentProjectId()}
          onSelect={(id) => window.dispatchEvent(new CustomEvent('air-desktop:open-project', { detail: id }))}
          onClose={() => setPickerOpen(false)}
        />
      ) : null}
      {toast ? <div className="desktop-toast" role="status">{toast}</div> : null}
    </>
  );

  return isDesktop ? (
    <div className="desktop-window" data-home-theme={theme}>
      {content}
    </div>
  ) : content;
}

mountApp(<LocalAppShell isDesktop={Boolean(window.airDesktop)} />);
