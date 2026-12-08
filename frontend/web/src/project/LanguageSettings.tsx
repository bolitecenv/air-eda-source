import { useState } from 'react';
import { createPortal } from 'react-dom';
import { LanguageSelect, useText } from '../common/language';
import { WorkspaceDialog } from './WorkspaceDialog';
import { WorkspaceIcon } from './WorkspaceIcon';

export function LanguageSettings() {
  const [open, setOpen] = useState(false);
  const t = useText();
  const title = t('表示設定', 'Display settings');
  return <>
    <button type="button" className="display-settings-button" title={title} aria-label={title} aria-haspopup="dialog" onClick={() => setOpen(true)}>
      <WorkspaceIcon name="globe" size={16} /><span>{title}</span>
    </button>
    {open && createPortal(<WorkspaceDialog title={title} onClose={() => setOpen(false)}>
      <LanguageSelect />
    </WorkspaceDialog>, document.body)}
  </>;
}
