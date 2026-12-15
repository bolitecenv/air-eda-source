import { useSyncExternalStore, type SetStateAction } from 'react';
import { loadViaDisplay } from './viaDisplay';

// The settings dialog and any open canvas share one browser preference.
// Keep the in-memory value usable even when local storage is unavailable.
export function displayPreference<T>(key: string, decode: (raw: string | null) => T, encode: (value: T) => string = JSON.stringify) {
  const read = () => {
    try { return decode(localStorage.getItem(key)); } catch { return decode(null); }
  };
  let value = read();
  const listeners = new Set<() => void>();
  const notify = () => listeners.forEach(listener => listener());
  const sync = (event: StorageEvent) => {
    if (event.key === key || event.key === null) { value = read(); notify(); }
  };
  const subscribe = (listener: () => void) => {
    if (!listeners.size) window.addEventListener('storage', sync);
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
      if (!listeners.size) window.removeEventListener('storage', sync);
    };
  };
  const set = (next: SetStateAction<T>) => {
    value = typeof next === 'function' ? (next as (prev: T) => T)(value) : next;
    try { localStorage.setItem(key, encode(value)); } catch { /* Session only. */ }
    notify();
  };
  return function usePreference() {
    return [useSyncExternalStore(subscribe, () => value), set] as const;
  };
}

export const useRenderer = displayPreference<boolean | null>('air-eda:pcb:webgl2',
  raw => raw === 'on' ? true : raw === 'off' ? false : null,
  value => value === null ? 'auto' : value ? 'on' : 'off');
export const useViaDisplay = displayPreference('air-eda:pcb:via-display', loadViaDisplay);
export const usePartSides = displayPreference('air-eda:pcb:part-sides', raw => {
  const stored = JSON.parse(raw ?? '{}');
  return { front: stored?.front !== false, back: stored?.back !== false };
});
export const POUR_DISPLAY_KEY = 'air-eda:pcb:zone-display';
export const usePourDisplay = displayPreference(POUR_DISPLAY_KEY, raw => {
  const stored = JSON.parse(raw ?? '{}');
  return { pourEntryMarkers: stored?.pourEntryMarkers !== false, solidActivePours: stored?.solidActivePours === true };
});
