import { useText } from '../language';
import { useEffect, useState } from 'react';
import { Modal } from '../Modal';
import {
  DEFAULT_KEY_BINDINGS,
  KEY_BINDING_ACTIONS,
  keyBindingConflicts,
  normalizeBindableKey,
  saveKeyBindings,
  useKeyBindings,
  type KeyBindingId,
  type KeyBindings,
} from './keyBindings';

type EditorProps = {
  onClose: () => void;
  onCapturingChange?: (capturing: boolean) => void;
};

/// Rebind the editors' single-key commands. Edits are a draft until saved, so
/// a half-finished swap (two actions briefly on one key) never reaches the
/// canvas.
export function KeyBindingsEditor({ onClose, onCapturingChange }: EditorProps) {
  const uiText = useText();
  const saved = useKeyBindings();
  const [draft, setDraft] = useState<KeyBindings>(saved);
  const [capturing, setCapturing] = useState<KeyBindingId | null>(null);
  const conflicts = keyBindingConflicts(draft);

  useEffect(() => {
    onCapturingChange?.(capturing !== null);
    return () => onCapturingChange?.(false);
  }, [capturing, onCapturingChange]);

  useEffect(() => {
    if (!capturing) {
      return;
    }
    // Capture phase, so the press is taken here before the dialog's own
    // Escape-to-close or any editor shortcut sees it.
    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === 'Escape') {
        setCapturing(null);
        return;
      }
      if (event.metaKey || event.ctrlKey || event.altKey) {
        return;
      }
      const key = normalizeBindableKey(event.key);
      if (!key) {
        return;
      }
      setDraft((previous) => ({ ...previous, [capturing]: key }));
      setCapturing(null);
    };
    window.addEventListener('keydown', onKeyDown, { capture: true });
    return () => window.removeEventListener('keydown', onKeyDown, { capture: true });
  }, [capturing]);

  return (
    <div className="key-bindings-content">
      <table className="key-bindings-table">
        <thead>
          <tr>
            <th>{uiText('画面', 'Editor')}</th>
            <th>{uiText('操作', 'Action')}</th>
            <th>{uiText('キー', 'Key')}</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {KEY_BINDING_ACTIONS.map((action) => (
            <tr key={action.id} className={conflicts.has(action.id) ? 'key-bindings-conflict' : undefined}>
              <td>{action.scope === 'Schematic' ? uiText('回路図', 'Schematic') : 'PCB'}</td>
              <td>{uiText(action.label, action.englishLabel)}</td>
              <td>
                <button
                  type="button"
                  className={`key-bindings-key ${capturing === action.id ? 'key-bindings-key-capturing' : ''}`}
                  onClick={() => setCapturing(action.id)}
                  aria-label={uiText(`${action.label} のキーを変更`, `Change shortcut: ${action.englishLabel}`)}
                >
                  {capturing === action.id ? uiText('キーを押す…', 'Press a key…') : <kbd>{draft[action.id].toUpperCase()}</kbd>}
                </button>
              </td>
              <td>
                {draft[action.id] !== action.defaultKey ? (
                  <button
                    type="button"
                    className="key-bindings-reset"
                    onClick={() => setDraft((previous) => ({ ...previous, [action.id]: action.defaultKey }))}
                  >
                    {uiText('既定', 'Default')} ({action.defaultKey.toUpperCase()})
                  </button>
                ) : null}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <p className="hint">
        {uiText('Esc・Delete・Ctrl/Cmd+Z などの共通操作は変更できません。', 'Shortcuts shared across editors, including Esc, Delete and Ctrl/Cmd+Z, are fixed.')}
        {conflicts.size > 0 ? uiText(' 同じ画面で同じキーが重複しています。', ' This key is already assigned in this editor.') : ''}
      </p>
      <div className="actions key-bindings-actions">
        <button type="button" className="ws-secondary" onClick={() => setDraft(DEFAULT_KEY_BINDINGS)}>
          {uiText('すべて既定に戻す', 'Reset all to defaults')}
        </button>
        <div className="key-bindings-actions-end">
          <button type="button" className="ws-secondary" onClick={onClose}>
            {uiText('取消', 'Cancel')}
          </button>
          <button
            type="button"
            className="ws-primary"
            disabled={conflicts.size > 0}
            onClick={() => {
              saveKeyBindings(draft);
              onClose();
            }}
          >
            {uiText('保存', 'Save')}
          </button>
        </div>
      </div>
    </div>
  );
}

type Props = {
  onClose: () => void;
};

export function KeyBindingsModal({ onClose }: Props) {
  const uiText = useText();
  return (
    <Modal title={uiText('キーボードショートカット', 'Key Bindings')} onClose={onClose} className="key-bindings-panel">
      <div className="overlay-content">
        <KeyBindingsEditor onClose={onClose} />
      </div>
    </Modal>
  );
}
