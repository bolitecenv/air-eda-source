import { describe, expect, it } from 'vitest';
import { undoRedoAction } from './useUndoRedoShortcut';

describe('undoRedoAction', () => {
  it('uses Ctrl/Cmd+Z for undo', () => {
    expect(undoRedoAction({ ctrlKey: true, metaKey: false, shiftKey: false, key: 'z' })).toBe('undo');
    expect(undoRedoAction({ ctrlKey: false, metaKey: true, shiftKey: false, key: 'Z' })).toBe('undo');
  });

  it('uses Ctrl+Y and Ctrl/Cmd+Shift+Z for redo', () => {
    expect(undoRedoAction({ ctrlKey: true, metaKey: false, shiftKey: false, key: 'y' })).toBe('redo');
    expect(undoRedoAction({ ctrlKey: true, metaKey: false, shiftKey: true, key: 'z' })).toBe('redo');
    expect(undoRedoAction({ ctrlKey: false, metaKey: true, shiftKey: true, key: 'Z' })).toBe('redo');
  });

  it('does not handle unmodified or unrelated keys', () => {
    expect(undoRedoAction({ ctrlKey: false, metaKey: false, shiftKey: false, key: 'z' })).toBeNull();
    expect(undoRedoAction({ ctrlKey: true, metaKey: false, shiftKey: false, key: 'x' })).toBeNull();
  });
});
