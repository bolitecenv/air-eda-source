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

type Props = {
  onClose: () => void;
};

/// Rebind the editors' single-key commands. Edits are a draft until saved, so
/// a half-finished swap (two actions briefly on one key) never reaches the
/// canvas.
export function KeyBindingsModal({ onClose }: Props) {
  const saved = useKeyBindings();
  const [draft, setDraft] = useState<KeyBindings>(saved);
  const [capturing, setCapturing] = useState<KeyBindingId | null>(null);
  const conflicts = keyBindingConflicts(draft);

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
    <Modal title="Key Bindings" onClose={onClose} className="key-bindings-panel">
      <div className="overlay-content key-bindings-content">
        <table className="key-bindings-table">
          <thead>
            <tr>
              <th>画面</th>
              <th>操作</th>
              <th>キー</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {KEY_BINDING_ACTIONS.map((action) => (
              <tr key={action.id} className={conflicts.has(action.id) ? 'key-bindings-conflict' : undefined}>
                <td>{action.scope}</td>
                <td>{action.label}</td>
                <td>
                  <button
                    type="button"
                    className={`key-bindings-key ${capturing === action.id ? 'key-bindings-key-capturing' : ''}`}
                    onClick={() => setCapturing(action.id)}
                    aria-label={`${action.label} のキーを変更`}
                  >
                    {capturing === action.id ? 'キーを押す…' : <kbd>{draft[action.id].toUpperCase()}</kbd>}
                  </button>
                </td>
                <td>
                  {draft[action.id] !== action.defaultKey ? (
                    <button
                      type="button"
                      className="key-bindings-reset"
                      onClick={() => setDraft((previous) => ({ ...previous, [action.id]: action.defaultKey }))}
                    >
                      既定 ({action.defaultKey.toUpperCase()})
                    </button>
                  ) : null}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        <p className="hint">
          Esc・Delete・Ctrl/Cmd+Z などの共通操作は変更できません。
          {conflicts.size > 0 ? ' 同じ画面で同じキーが重複しています。' : ''}
        </p>
        <div className="actions">
          <button type="button" onClick={() => setDraft(DEFAULT_KEY_BINDINGS)}>
            すべて既定に戻す
          </button>
          <button type="button" onClick={onClose}>
            取消
          </button>
          <button
            type="button"
            disabled={conflicts.size > 0}
            onClick={() => {
              saveKeyBindings(draft);
              onClose();
            }}
          >
            保存
          </button>
        </div>
      </div>
    </Modal>
  );
}
