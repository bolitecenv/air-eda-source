import { useEffect, useState } from 'react';
import { useText } from '../common/language';
import { Modal } from '../common/Modal';

type RectBounds = {
  x: number;
  y: number;
  width: number;
  height: number;
};

type Props = {
  open: boolean;
  rect: RectBounds | null;
  defaultRefdes: string;
  busy: boolean;
  onConfirm: (values: { name: string; refdes: string; openAfterCreate: boolean }) => void;
  onClose: () => void;
};

export function CreateModuleModal(props: Props) {
  const uiText = useText();
  const [name, setName] = useState('');
  const [refdes, setRefdes] = useState(props.defaultRefdes);
  const [openAfterCreate, setOpenAfterCreate] = useState(true);

  useEffect(() => {
    if (!props.open) return;
    setName('');
    setRefdes(props.defaultRefdes);
    setOpenAfterCreate(true);
  }, [props.open, props.defaultRefdes]);

  if (!props.open || !props.rect) {
    return null;
  }

  const trimmedName = name.trim();
  const trimmedRefdes = refdes.trim() || props.defaultRefdes;
  const finalWidth = Math.max(180, Math.round(props.rect.width));
  const finalHeight = Math.max(80, Math.round(props.rect.height));

  return (
    <Modal
      title={uiText('新しいモジュールを作成', 'Create Module')}
      onClose={props.onClose}
      className="schematic-create-module-dialog project-light"
    >
      <form
        className="overlay-content schematic-create-module-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (!trimmedName || props.busy) return;
          props.onConfirm({
            name: trimmedName,
            refdes: trimmedRefdes,
            openAfterCreate,
          });
        }}
      >
        <label className="schematic-create-module-field">
          <span>{uiText('モジュール名', 'Module name')}</span>
          <input
            autoFocus
            value={name}
            disabled={props.busy}
            placeholder={uiText('例: Power / MCU / USB_IF', 'e.g. Power, MCU, USB_IF')}
            onChange={(event) => setName(event.target.value)}
          />
        </label>

        <label className="schematic-create-module-field">
          <span>{uiText('参照符号 (RefDes)', 'Reference designator')}</span>
          <input
            value={refdes}
            disabled={props.busy}
            placeholder={props.defaultRefdes}
            onChange={(event) => setRefdes(event.target.value)}
          />
        </label>

        <div className="schematic-create-module-meta">
          {uiText(
            `配置位置: (${Math.round(props.rect.x)}, ${Math.round(props.rect.y)}) ・ サイズ: ${finalWidth} × ${finalHeight}`,
            `Position: (${Math.round(props.rect.x)}, ${Math.round(props.rect.y)}) · Size: ${finalWidth} × ${finalHeight}`,
          )}
        </div>

        <label className="schematic-create-module-check">
          <input
            type="checkbox"
            checked={openAfterCreate}
            disabled={props.busy}
            onChange={(event) => setOpenAfterCreate(event.target.checked)}
          />
          <span>{uiText('作成後にモジュールの回路図へ移動する', 'Open module schematic after creating')}</span>
        </label>

        <div className="schematic-create-module-actions">
          <button
            type="button"
            className="schematic-fp-btn schematic-fp-btn-secondary"
            disabled={props.busy}
            onClick={props.onClose}
          >
            {uiText('キャンセル', 'Cancel')}
          </button>
          <button
            type="submit"
            className="schematic-fp-btn"
            disabled={props.busy || !trimmedName}
          >
            {uiText('作成して配置', 'Create & Place')}
          </button>
        </div>
      </form>
    </Modal>
  );
}
