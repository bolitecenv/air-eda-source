import { useText } from '../common/language';
import { Modal } from '../common/Modal';

export type StaleValueFix = { id: string; refdes: string; from: string; to: string };

type Props = {
  fixes: StaleValueFix[];
  busy: boolean;
  onApply: () => Promise<boolean>;
  onClose: () => void;
};

/// Review, then replace, the Values still set to a library id. Shown as a list
/// first because it rewrites many parts at once; the whole batch is one
/// ChangeSet, so a single Undo takes it back.
export function StaleValuesModal({ fixes, busy, onApply, onClose }: Props) {
  const uiText = useText();
  return (
    <Modal title="Value の整理" onClose={onClose} className="key-bindings-panel">
      <div className="overlay-content">
        <p className="hint">
          ライブラリ ID がそのまま入っている Value を、品番・シンボル名・受動部品の記号（R / C / L / FB）に置き換えます。
        </p>
        <table className="key-bindings-table">
          <thead>
            <tr>
              <th>Ref</th>
              <th>現在</th>
              <th>変更後</th>
            </tr>
          </thead>
          <tbody>
            {fixes.map((fix) => (
              <tr key={fix.id}>
                <td>{fix.refdes}</td>
                <td><code>{fix.from}</code></td>
                <td><code>{fix.to}</code></td>
              </tr>
            ))}
          </tbody>
        </table>
        <div className="actions">
          <button type="button" onClick={onClose}>{uiText('取消', 'Cancel')}</button>
          <button
            type="button"
            disabled={busy || fixes.length === 0}
            onClick={() => {
              void onApply().then((ok) => {
                if (ok) onClose();
              });
            }}
          >
            {fixes.length}件を適用
          </button>
        </div>
      </div>
    </Modal>
  );
}
