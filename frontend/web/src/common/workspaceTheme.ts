import { useCallback, useEffect, useState } from 'react';

export type WorkspaceTheme = 'porcelain' | 'graphite';

const STORAGE_KEY = 'air-eda.home-theme';
const THEME_EVENT = 'air-eda:workspace-theme-changed';

type DesktopBridge = {
  homeTheme?: (theme?: WorkspaceTheme) => Promise<WorkspaceTheme>;
  onHomeThemeChange?: (callback: (theme: WorkspaceTheme) => void) => () => void;
};

function desktopBridge(): DesktopBridge | undefined {
  if (typeof window === 'undefined') return undefined;
  return (window as Window & { airDesktop?: DesktopBridge }).airDesktop;
}

export function normalizeWorkspaceTheme(value: unknown): WorkspaceTheme {
  return value === 'graphite' ? 'graphite' : 'porcelain';
}

export function readStoredWorkspaceTheme(): WorkspaceTheme {
  try {
    return normalizeWorkspaceTheme(localStorage.getItem(STORAGE_KEY));
  } catch {
    return 'porcelain';
  }
}

export function applyWorkspaceTheme(theme: WorkspaceTheme): void {
  if (typeof document === 'undefined') return;
  document.documentElement.dataset.workspaceTheme = theme;
}

export function useWorkspaceTheme() {
  const [theme, setThemeState] = useState<WorkspaceTheme>(() => {
    const initial = desktopBridge()?.homeTheme ? 'porcelain' : readStoredWorkspaceTheme();
    applyWorkspaceTheme(initial);
    return initial;
  });
  const [ready, setReady] = useState(() => !desktopBridge()?.homeTheme);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    let active = true;
    const bridge = desktopBridge();

    async function load() {
      try {
        const stored = bridge?.homeTheme ? await bridge.homeTheme() : readStoredWorkspaceTheme();
        const next = normalizeWorkspaceTheme(stored);
        if (active) {
          setThemeState(next);
          applyWorkspaceTheme(next);
          setReady(true);
        }
      } catch {
        if (active) {
          setThemeState('porcelain');
          applyWorkspaceTheme('porcelain');
          setError('配色設定を読み込めませんでした。');
          setReady(true);
        }
      }
    }

    void load();

    const offDesktop = bridge?.onHomeThemeChange?.((next) => {
      const normalized = normalizeWorkspaceTheme(next);
      setThemeState(normalized);
      applyWorkspaceTheme(normalized);
    });

    const onCustom = (event: Event) => {
      const next = normalizeWorkspaceTheme((event as CustomEvent<WorkspaceTheme>).detail);
      setThemeState(next);
      applyWorkspaceTheme(next);
    };

    const onStorage = (event: StorageEvent) => {
      if (event.key === STORAGE_KEY || event.key === null) {
        const next = readStoredWorkspaceTheme();
        setThemeState(next);
        applyWorkspaceTheme(next);
      }
    };

    window.addEventListener(THEME_EVENT, onCustom);
    window.addEventListener('storage', onStorage);
    return () => {
      active = false;
      offDesktop?.();
      window.removeEventListener(THEME_EVENT, onCustom);
      window.removeEventListener('storage', onStorage);
    };
  }, []);

  const setTheme = useCallback(async (next: WorkspaceTheme) => {
    const previous = theme;
    setThemeState(next);
    applyWorkspaceTheme(next);
    window.dispatchEvent(new CustomEvent<WorkspaceTheme>(THEME_EVENT, { detail: next }));
    setSaving(true);
    setError('');
    try {
      const bridge = desktopBridge();
      if (bridge?.homeTheme) {
        await bridge.homeTheme(next);
      } else {
        localStorage.setItem(STORAGE_KEY, next);
      }
    } catch {
      setThemeState(previous);
      applyWorkspaceTheme(previous);
      window.dispatchEvent(new CustomEvent<WorkspaceTheme>(THEME_EVENT, { detail: previous }));
      setError('配色を保存できませんでした。もう一度お試しください。');
    } finally {
      setSaving(false);
    }
  }, [theme]);

  return { theme, ready, saving, error, setTheme };
}

function useStoredBooleanPreference(storageKey: string, eventName: string, defaultValue: boolean) {
  const read = () => {
    try {
      const raw = localStorage.getItem(storageKey);
      if (raw === 'true') return true;
      if (raw === 'false') return false;
      return defaultValue;
    } catch {
      return defaultValue;
    }
  };
  const [value, setValueState] = useState<boolean>(read);

  useEffect(() => {
    const onCustom = (event: Event) => {
      setValueState(Boolean((event as CustomEvent<boolean>).detail));
    };
    const onStorage = (event: StorageEvent) => {
      if (event.key === storageKey || event.key === null) {
        setValueState(read());
      }
    };
    window.addEventListener(eventName, onCustom);
    window.addEventListener('storage', onStorage);
    return () => {
      window.removeEventListener(eventName, onCustom);
      window.removeEventListener('storage', onStorage);
    };
  }, [storageKey, eventName]);

  const setValue = useCallback((next: boolean | ((current: boolean) => boolean)) => {
    setValueState((current) => {
      const resolved = typeof next === 'function' ? next(current) : next;
      try {
        localStorage.setItem(storageKey, resolved ? 'true' : 'false');
      } catch {
        // Ignore storage errors; keep session preference.
      }
      window.dispatchEvent(new CustomEvent<boolean>(eventName, { detail: resolved }));
      return resolved;
    });
  }, [storageKey, eventName]);

  return [value, setValue] as const;
}

export function useActivityTimelinePreference() {
  return useStoredBooleanPreference('air-eda.activity-expanded', 'air-eda:activity-expanded-changed', true);
}

export function useLiveSyncPreference() {
  return useStoredBooleanPreference('air-eda.live-sync', 'air-eda:live-sync-changed', true);
}

export function useCloudAutoSyncPreference() {
  return useStoredBooleanPreference('air-eda.cloud-auto-sync', 'air-eda:cloud-auto-sync-changed', true);
}
