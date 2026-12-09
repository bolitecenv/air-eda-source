import { useState } from 'react';
import { KeyBindingsEditor } from '../common/keyboard';
import { LanguageSelect, useText } from '../common/language';
import { WorkspaceDialog } from './WorkspaceDialog';
import { WorkspaceIcon } from './WorkspaceIcon';

type SettingsTab = 'display' | 'keybindings' | 'sync';

type Props = {
  activityExpanded: boolean;
  onActivityExpandedChange: (expanded: boolean) => void;
  liveSync: boolean;
  onLiveSyncChange: (enabled: boolean) => void;
  status: string;
  busy: boolean;
  onReload: () => void;
  onClose: () => void;
};

export function EditorSettingsModal({
  activityExpanded,
  onActivityExpandedChange,
  liveSync,
  onLiveSyncChange,
  status,
  busy,
  onReload,
  onClose,
}: Props) {
  const uiText = useText();
  const [tab, setTab] = useState<SettingsTab>('display');
  const [capturingKey, setCapturingKey] = useState(false);

  return (
    <WorkspaceDialog
      title={uiText('設定', 'Settings')}
      onClose={onClose}
      disableEscapeClose={capturingKey}
    >
      <div className="editor-settings-modal">
        <div className="editor-settings-tabs" role="tablist" aria-label={uiText('設定項目', 'Settings sections')}>
          <button
            type="button"
            role="tab"
            id="editor-settings-tab-display"
            aria-selected={tab === 'display'}
            aria-controls="editor-settings-panel-display"
            className={`editor-settings-tab ${tab === 'display' ? 'is-active' : ''}`}
            onClick={() => setTab('display')}
          >
            <WorkspaceIcon name="globe" size={15} />
            <span>{uiText('表示設定', 'Display')}</span>
          </button>
          <button
            type="button"
            role="tab"
            id="editor-settings-tab-keybindings"
            aria-selected={tab === 'keybindings'}
            aria-controls="editor-settings-panel-keybindings"
            className={`editor-settings-tab ${tab === 'keybindings' ? 'is-active' : ''}`}
            onClick={() => setTab('keybindings')}
          >
            <WorkspaceIcon name="keyboard" size={15} />
            <span>{uiText('キーバインド', 'Key Bindings')}</span>
          </button>
          <button
            type="button"
            role="tab"
            id="editor-settings-tab-sync"
            aria-selected={tab === 'sync'}
            aria-controls="editor-settings-panel-sync"
            className={`editor-settings-tab ${tab === 'sync' ? 'is-active' : ''}`}
            onClick={() => setTab('sync')}
          >
            <WorkspaceIcon name="refresh" size={15} />
            <span>{uiText('同期', 'Sync')}</span>
          </button>
        </div>

        {tab === 'display' ? (
          <div
            role="tabpanel"
            id="editor-settings-panel-display"
            aria-labelledby="editor-settings-tab-display"
            className="editor-settings-panel"
          >
            <section className="editor-settings-group">
              <h3>{uiText('言語', 'Language')}</h3>
              <LanguageSelect />
            </section>

            <section className="editor-settings-group">
              <h3>{uiText('画面レイアウト', 'Workspace layout')}</h3>
              <label className="editor-settings-checkbox">
                <input
                  type="checkbox"
                  checked={activityExpanded}
                  onChange={(event) => onActivityExpandedChange(event.target.checked)}
                />
                <span>{uiText('画面下の作業履歴タイムラインを表示', 'Show bottom activity timeline')}</span>
              </label>
              <p className="editor-settings-hint">
                {uiText(
                  '閉じた場合も画面右下の「履歴」ボタンからいつでも再表示できます。',
                  'When hidden, you can reopen it anytime from the History button at the bottom right.',
                )}
              </p>
            </section>
          </div>
        ) : tab === 'keybindings' ? (
          <div
            role="tabpanel"
            id="editor-settings-panel-keybindings"
            aria-labelledby="editor-settings-tab-keybindings"
            className="editor-settings-panel"
          >
            <KeyBindingsEditor onClose={onClose} onCapturingChange={setCapturingKey} />
          </div>
        ) : (
          <div
            role="tabpanel"
            id="editor-settings-panel-sync"
            aria-labelledby="editor-settings-tab-sync"
            className="editor-settings-panel"
          >
            <section className="editor-settings-group">
              <h3>{uiText('更新の同期', 'Sync changes')}</h3>
              <label className="editor-settings-checkbox">
                <input
                  type="checkbox"
                  checked={liveSync}
                  onChange={(event) => onLiveSyncChange(event.target.checked)}
                />
                <span>{uiText('他の操作による設計の更新を自動で取り込む', 'Automatically load changes from other sessions')}</span>
              </label>
              <div className="editor-settings-sync-row">
                <p className="editor-settings-hint" role="status">
                  {status || uiText(
                    '通常は自動で最新状態に同期されます。手動で取り込みたい場合のみ再読み込みできます。',
                    'Changes sync automatically by default. Reload manually only if needed.',
                  )}
                </p>
                <button
                  type="button"
                  className="ws-secondary editor-settings-reload-btn"
                  disabled={busy}
                  onClick={onReload}
                >
                  <WorkspaceIcon name="refresh" size={14} />
                  <span>{uiText('今すぐ再読み込み', 'Reload now')}</span>
                </button>
              </div>
            </section>
          </div>
        )}
      </div>
    </WorkspaceDialog>
  );
}
