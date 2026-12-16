import { useState } from 'react';
import { KeyBindingsEditor } from '../common/keyboard';
import { LanguageSelect, useErrorText, useText } from '../common/language';
import { SHEET_COLOR_PRESETS, useSheetColors } from '../common/sheetColors';
import {
  useActivityTimelinePreference,
  useCloudAutoSyncPreference,
  useLiveSyncPreference,
  useWorkspaceTheme,
} from '../common/workspaceTheme';
import { PcbDisplaySettings } from './PcbDisplaySettings';
import { WorkspaceDialog } from './WorkspaceDialog';
import { WorkspaceIcon } from './WorkspaceIcon';
import '../styles/project-workspace.css';

type SettingsTab = 'pcb' | 'display' | 'keybindings' | 'sync';

type Props = {
  projectSync?: {
    status: string;
    busy: boolean;
    onReload: () => void;
  };
  onClose: () => void;
};

export function EditorSettingsModal({ projectSync, onClose }: Props) {
  const uiText = useText();
  const describeError = useErrorText();
  const { theme, saving: savingTheme, error: themeError, setTheme } = useWorkspaceTheme();
  const [sheetColors, setSheetColors] = useSheetColors();
  const [activityExpanded, setActivityExpanded] = useActivityTimelinePreference();
  const [liveSync, setLiveSync] = useLiveSyncPreference();
  const [cloudAutoSync, setCloudAutoSync] = useCloudAutoSyncPreference();
  const desktop = typeof window !== 'undefined' && Boolean((window as Window & { airDesktop?: unknown }).airDesktop);
  const [tab, setTab] = useState<SettingsTab>('display');
  const [capturingKey, setCapturingKey] = useState(false);

  const activeSheetPreset = SHEET_COLOR_PRESETS.find(
    (preset) =>
      preset.colors.background === sheetColors.background
      && preset.colors.grid === sheetColors.grid
      && preset.colors.wire === sheetColors.wire,
  );

  return (
    <WorkspaceDialog
      title={uiText('設定', 'Settings')}
      busy={savingTheme}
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
          <button type="button" role="tab" id="editor-settings-tab-pcb" aria-selected={tab === 'pcb'}
            aria-controls="editor-settings-panel-pcb" className={`editor-settings-tab ${tab === 'pcb' ? 'is-active' : ''}`}
            onClick={() => setTab('pcb')}>
            <WorkspaceIcon name="board" size={15} />
            <span>{uiText('PCB表示', 'PCB display')}</span>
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

        {tab === 'pcb' ? <PcbDisplaySettings /> : tab === 'display' ? (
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
              <h3>{uiText('画面の配色', 'Workspace colors')}</h3>
              <fieldset className="editor-theme-options" disabled={savingTheme}>
                {(['porcelain', 'graphite'] as const).map((value) => (
                  <label data-swatch={value} key={value} className={theme === value ? 'is-selected' : undefined}>
                    <input
                      type="radio"
                      name="editor-workspace-theme"
                      checked={theme === value}
                      onChange={() => void setTheme(value)}
                    />
                    <span>
                      {value === 'porcelain'
                        ? uiText('白磁色と深緑', 'Porcelain and green')
                        : uiText('グラファイトと銅色', 'Graphite and copper')}
                    </span>
                    <span className="editor-theme-swatch" aria-hidden="true" />
                  </label>
                ))}
              </fieldset>
              {themeError ? <p className="editor-settings-error" role="alert">{describeError(themeError)}</p> : null}
            </section>

            <section className="editor-settings-group">
              <h3>{uiText('回路図の配色', 'Schematic colors')}</h3>
              <div className="editor-sheet-color-presets" role="group" aria-label={uiText('回路図の配色プリセット', 'Schematic color presets')}>
                {SHEET_COLOR_PRESETS.map((preset) => {
                  const selected = activeSheetPreset?.name === preset.name;
                  return (
                    <button
                      key={preset.name}
                      type="button"
                      className={`editor-sheet-color-preset ${selected ? 'is-selected' : ''}`}
                      aria-pressed={selected}
                      onClick={() => setSheetColors(preset.colors)}
                    >
                      <span className="editor-sheet-color-swatch" style={{ background: preset.colors.background }} aria-hidden="true">
                        <span className="editor-sheet-color-swatch-grid" style={{ background: preset.colors.grid }} />
                        <span className="editor-sheet-color-swatch-wire" style={{ background: preset.colors.wire }} />
                      </span>
                      <span>{uiText(preset.japaneseLabel, preset.label)}</span>
                    </button>
                  );
                })}
              </div>
              <div className="editor-sheet-color-pickers">
                {(
                  [
                    { key: 'background', label: uiText('背景', 'Background') },
                    { key: 'grid', label: uiText('グリッド', 'Grid') },
                    { key: 'wire', label: uiText('配線', 'Wire') },
                  ] as const
                ).map((row) => (
                  <label className="editor-sheet-color-picker" key={row.key} htmlFor={`editor-sheet-color-${row.key}`}>
                    <span>{row.label}</span>
                    <input
                      id={`editor-sheet-color-${row.key}`}
                      type="color"
                      value={sheetColors[row.key]}
                      onChange={(event) => setSheetColors({ ...sheetColors, [row.key]: event.target.value })}
                    />
                  </label>
                ))}
              </div>
              <p className="editor-settings-hint">
                {uiText('表示だけの設定です。ブラウザに保存され、回路データには入りません。', 'Display preference saved in this browser; not stored in the project.')}
              </p>
            </section>

            <section className="editor-settings-group">
              <h3>{uiText('画面レイアウト', 'Workspace layout')}</h3>
              <label className="editor-settings-checkbox">
                <input
                  type="checkbox"
                  checked={activityExpanded}
                  onChange={(event) => setActivityExpanded(event.target.checked)}
                />
                <span>{uiText('画面下の作業履歴タイムラインを表示', 'Show bottom activity timeline')}</span>
              </label>
              <p className="editor-settings-hint">
                {uiText(
                  '閉じた場合も編集画面右下の「履歴」ボタンからいつでも再表示できます。',
                  'When hidden, you can reopen it anytime from the History button at the bottom right of the editor.',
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
                  onChange={(event) => setLiveSync(event.target.checked)}
                />
                <span>{uiText('他の操作による設計の更新を自動で取り込む', 'Automatically load changes from other sessions')}</span>
              </label>
              <div className="editor-settings-sync-row">
                <p className="editor-settings-hint" role="status">
                  {projectSync?.status || uiText(
                    '通常は自動で最新状態に同期されます。手動で取り込みたい場合のみ再読み込みできます。',
                    'Changes sync automatically by default. Reload manually only if needed.',
                  )}
                </p>
                {projectSync ? (
                  <button
                    type="button"
                    className="ws-secondary editor-settings-reload-btn"
                    disabled={projectSync.busy}
                    onClick={projectSync.onReload}
                  >
                    <WorkspaceIcon name="refresh" size={14} />
                    <span>{uiText('今すぐ再読み込み', 'Reload now')}</span>
                  </button>
                ) : null}
              </div>
            </section>
            {desktop ? (
              <section className="editor-settings-group">
                <h3>{uiText('クラウド自動同期', 'Cloud auto-sync')}</h3>
                <label className="editor-settings-checkbox">
                  <input
                    type="checkbox"
                    checked={cloudAutoSync}
                    onChange={(event) => setCloudAutoSync(event.target.checked)}
                  />
                  <span>{uiText('クラウド同期プロジェクトを自動で双方向同期する', 'Automatically sync linked cloud projects')}</span>
                </label>
                <p className="editor-settings-hint">
                  {uiText(
                    'オンにすると、プロジェクトを開いた時の最新取り込み・編集停止後や MCP 更新後の自動送信を行います。Web 側と競合した場合は自動で上書きせず確認ダイアログを表示します。',
                    'When enabled, linked projects auto-pull on open and auto-push after local or MCP edits. Conflicts always ask before overwriting.',
                  )}
                </p>
              </section>
            ) : null}
          </div>
        )}
      </div>
    </WorkspaceDialog>
  );
}
