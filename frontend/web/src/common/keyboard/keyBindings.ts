import { useSyncExternalStore } from 'react';

/// The single-key commands an operator may rebind. Escape, Delete and the
/// Ctrl/Cmd chords stay fixed: they mean the same thing in every editor, and
/// rebinding them would only make the app disagree with the rest of the OS.
export const KEY_BINDING_ACTIONS = [
  { id: 'schematic.move', scope: 'Schematic', labelKey: 'shortcut.schematic.move', defaultKey: 'm' },
  { id: 'schematic.wire', scope: 'Schematic', labelKey: 'shortcut.schematic.wire', defaultKey: 'w' },
  { id: 'schematic.label', scope: 'Schematic', labelKey: 'shortcut.schematic.label', defaultKey: 'l' },
  { id: 'schematic.addPart', scope: 'Schematic', labelKey: 'shortcut.schematic.addPart', defaultKey: 'a' },
  { id: 'schematic.fit', scope: 'Schematic', labelKey: 'shortcut.schematic.fit', defaultKey: 'f' },
  { id: 'schematic.rotate', scope: 'Schematic', labelKey: 'shortcut.schematic.rotate', defaultKey: 'r' },
  { id: 'schematic.properties', scope: 'Schematic', labelKey: 'shortcut.schematic.properties', defaultKey: 'e' },
  { id: 'schematic.mirrorLabel', scope: 'Schematic', labelKey: 'shortcut.schematic.mirrorLabel', defaultKey: 'x' },
  { id: 'schematic.showInPcb', scope: 'Schematic', labelKey: 'shortcut.schematic.showInPcb', defaultKey: 's' },
  { id: 'schematic.noConnectTool', scope: 'Schematic', labelKey: 'shortcut.schematic.noConnectTool', defaultKey: 'q' },
  { id: 'pcb.route', scope: 'PCB', labelKey: 'shortcut.pcb.route', defaultKey: 'x' },
  { id: 'pcb.fit', scope: 'PCB', labelKey: 'shortcut.pcb.fit', defaultKey: 'z' },
  { id: 'pcb.rotate', scope: 'PCB', labelKey: 'shortcut.pcb.rotate', defaultKey: 'r' },
  { id: 'pcb.flip', scope: 'PCB', labelKey: 'shortcut.pcb.flip', defaultKey: 'f' },
  { id: 'pcb.toggleRouteLayer', scope: 'PCB', labelKey: 'shortcut.pcb.toggleRouteLayer', defaultKey: 'v' },
  { id: 'pcb.showInSchematic', scope: 'PCB', labelKey: 'shortcut.pcb.showInSchematic', defaultKey: 's' },
  { id: 'pcb.toggleSeeThrough', scope: 'PCB', labelKey: 'shortcut.pcb.toggleSeeThrough', defaultKey: 'h' },
  { id: 'pcb.selectConnected', scope: 'PCB', labelKey: 'shortcut.pcb.selectConnected', defaultKey: 'u' },
  { id: 'pcb.refillZones', scope: 'PCB', labelKey: 'shortcut.pcb.refillZones', defaultKey: 'b' },
] as const;

export type KeyBindingAction = (typeof KEY_BINDING_ACTIONS)[number];
export type KeyBindingId = KeyBindingAction['id'];
export type KeyBindings = Record<KeyBindingId, string>;

/// Per browser, not per project: key bindings belong to the operator's hands.
const STORAGE_KEY = 'air-eda.keyBindings';

export const DEFAULT_KEY_BINDINGS = Object.fromEntries(
  KEY_BINDING_ACTIONS.map((action) => [action.id, action.defaultKey]),
) as KeyBindings;

/// A key an operator can bind: one printable character, not a space. Stored
/// lowercased, so Shift does not make a second binding of the same key.
export function normalizeBindableKey(key: string): string | null {
  if (key.length !== 1 || key.trim() === '') {
    return null;
  }
  return key.toLowerCase();
}

function read(): KeyBindings {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      return DEFAULT_KEY_BINDINGS;
    }
    const stored = JSON.parse(raw) as Record<string, unknown>;
    const merged = { ...DEFAULT_KEY_BINDINGS };
    for (const action of KEY_BINDING_ACTIONS) {
      const value = stored[action.id];
      const key = typeof value === 'string' ? normalizeBindableKey(value) : null;
      if (key) {
        merged[action.id] = key;
      }
    }
    return merged;
  } catch {
    return DEFAULT_KEY_BINDINGS;
  }
}

let current: KeyBindings | null = null;
const listeners = new Set<() => void>();

function snapshot(): KeyBindings {
  current ??= read();
  return current;
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function saveKeyBindings(next: KeyBindings) {
  current = { ...next };
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(current));
  } catch {
    /* the bindings still hold for this session */
  }
  listeners.forEach((listener) => listener());
}

/// Actions in the same scope bound to the same key. Both would fire on one
/// press, so the settings dialog refuses to save while any remain.
export function keyBindingConflicts(bindings: KeyBindings): Set<KeyBindingId> {
  const conflicts = new Set<KeyBindingId>();
  for (const a of KEY_BINDING_ACTIONS) {
    for (const b of KEY_BINDING_ACTIONS) {
      if (a.id !== b.id && a.scope === b.scope && bindings[a.id] === bindings[b.id]) {
        conflicts.add(a.id);
      }
    }
  }
  return conflicts;
}

export function useKeyBindings(): KeyBindings {
  return useSyncExternalStore(subscribe, snapshot, () => DEFAULT_KEY_BINDINGS);
}

export function useKeyBinding(id: KeyBindingId): string {
  return useKeyBindings()[id];
}
