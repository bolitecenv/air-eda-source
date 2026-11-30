import { useEffect } from 'react';
import { isEditableTarget } from './useKeyShortcut';

type Params = {
  enabled: boolean;
  onUndo: () => void;
  onRedo: () => void;
};

type ShortcutKey = Pick<KeyboardEvent, 'ctrlKey' | 'metaKey' | 'shiftKey' | 'key'>;

export function undoRedoAction(event: ShortcutKey): 'undo' | 'redo' | null {
  if (!(event.metaKey || event.ctrlKey) || !event.key) {
    return null;
  }

  switch (event.key.toLowerCase()) {
    case 'z':
      // Ctrl/Cmd+Shift+Z is the conventional alternate Redo shortcut.
      return event.shiftKey ? 'redo' : 'undo';
    case 'y':
      // Ctrl+Y is the conventional Redo shortcut on Windows and Linux.
      return 'redo';
    default:
      return null;
  }
}

export function useUndoRedoShortcut({ enabled, onUndo, onRedo }: Params) {
  useEffect(() => {
    if (!enabled) {
      return;
    }

    const onKeyDown = (event: KeyboardEvent) => {
      const action = undoRedoAction(event);
      if (!action) {
        return;
      }
      if (isEditableTarget(event.target)) {
        return;
      }

      event.preventDefault();
      if (action === 'redo') {
        onRedo();
      } else {
        onUndo();
      }
    };

    // Listen while the event is travelling down the tree. Canvas tools and
    // overlays can stop bubbling events, but must not make design history
    // shortcuts disappear.
    window.addEventListener('keydown', onKeyDown, { capture: true });
    return () => {
      window.removeEventListener('keydown', onKeyDown, { capture: true });
    };
  }, [enabled, onUndo, onRedo]);
}
