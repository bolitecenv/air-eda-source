import { useSyncExternalStore } from 'react';

/// The single-key commands an operator may rebind. Escape, Delete and the
/// Ctrl/Cmd chords stay fixed: they mean the same thing in every editor, and
/// rebinding them would only make the app disagree with the rest of the OS.
export const KEY_BINDING_ACTIONS = [
  { id: 'schematic.move', scope: 'Schematic', label: '移動ツール', englishLabel: 'Move tool', defaultKey: 'm' },
  { id: 'schematic.wire', scope: 'Schematic', label: '配線ツール', englishLabel: 'Wire tool', defaultKey: 'w' },
  { id: 'schematic.label', scope: 'Schematic', label: 'ネットラベルツール', englishLabel: 'Net label tool', defaultKey: 'l' },
  { id: 'schematic.addPart', scope: 'Schematic', label: '部品を追加', englishLabel: 'Add parts', defaultKey: 'a' },
  { id: 'schematic.fit', scope: 'Schematic', label: '全体表示', englishLabel: 'Fit to sheet', defaultKey: 'f' },
  { id: 'schematic.rotate', scope: 'Schematic', label: '選択部品を90°回転', englishLabel: 'Rotate selected component 90°', defaultKey: 'r' },
  { id: 'schematic.properties', scope: 'Schematic', label: '選択した部品/モジュール/ラベルのプロパティ', englishLabel: 'Properties of the selected part, module, or label', defaultKey: 'e' },
  { id: 'schematic.mirrorLabel', scope: 'Schematic', label: '選択ラベルを左右反転', englishLabel: 'Mirror selected label', defaultKey: 'x' },
  { id: 'schematic.showInPcb', scope: 'Schematic', label: '選択部品を PCB で表示', englishLabel: 'Show selected part on PCB', defaultKey: 's' },
  { id: 'schematic.noConnectTool', scope: 'Schematic', label: 'No Connect ツール', englishLabel: 'No-connect tool', defaultKey: 'q' },
  { id: 'pcb.route', scope: 'PCB', label: '配線ツール', englishLabel: 'Route tool', defaultKey: 'x' },
  { id: 'pcb.fit', scope: 'PCB', label: '基板全体を表示', englishLabel: 'Fit board to view', defaultKey: 'z' },
  { id: 'pcb.rotate', scope: 'PCB', label: '選択フットプリントを90°回転', englishLabel: 'Rotate selected footprint 90°', defaultKey: 'r' },
  { id: 'pcb.flip', scope: 'PCB', label: '選択フットプリントを裏返す', englishLabel: 'Flip selected footprint', defaultKey: 'f' },
  { id: 'pcb.toggleRouteLayer', scope: 'PCB', label: '配線中のレイヤ切替', englishLabel: 'Switch layer while routing', defaultKey: 'v' },
  { id: 'pcb.showInSchematic', scope: 'PCB', label: '選択パーツを回路図で表示', englishLabel: 'Show selected part in schematic', defaultKey: 's' },
  { id: 'pcb.toggleSeeThrough', scope: 'PCB', label: '透過表示の切替（KiCad の不透明度）', englishLabel: 'Toggle see-through view', defaultKey: 'h' },
  { id: 'pcb.selectConnected', scope: 'PCB', label: 'つながった配線を選択（もう一度でネット全体）', englishLabel: 'Select connected tracks (press again for the entire net)', defaultKey: 'u' },
  { id: 'pcb.refillZones', scope: 'PCB', label: 'すべてのベタ（ゾーン）を再充填', englishLabel: 'Refill all copper zones', defaultKey: 'b' },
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
