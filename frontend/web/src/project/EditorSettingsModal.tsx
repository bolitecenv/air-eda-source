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
      title={uiText('ui.settings')}
      busy={savingTheme}
      onClose={onClose}
      disableEscapeClose={capturingKey}
    >
      <div className="editor-settings-modal">
        <div className="editor-settings-tabs" role="tablist" aria-label={uiText('ui.settings_sections')}>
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
            <span>{uiText('ui.display_2')}</span>
          </button>
          <button type="button" role="tab" id="editor-settings-tab-pcb" aria-selected={tab === 'pcb'}
            aria-controls="editor-settings-panel-pcb" className={`editor-settings-tab ${tab === 'pcb' ? 'is-active' : ''}`}
            onClick={() => setTab('pcb')}>
            <WorkspaceIcon name="board" size={15} />
            <span>{uiText('ui.pcb_display')}</span>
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
            <span>{uiText('ui.key_bindings_2')}</span>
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
            <span>{uiText('ui.sync')}</span>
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
              <h3>{uiText('ui.language')}</h3>
              <LanguageSelect />
            </section>

            <section className="editor-settings-group">
              <h3>{uiText('ui.workspace_colors')}</h3>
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
                        ? uiText('ui.porcelain_and_green')
                        : uiText('ui.graphite_and_copper')}
                    </span>
                    <span className="editor-theme-swatch" aria-hidden="true" />
                  </label>
                ))}
              </fieldset>
              {themeError ? <p className="editor-settings-error" role="alert">{describeError(themeError)}</p> : null}
            </section>

            <section className="editor-settings-group">
              <h3>{uiText('ui.schematic_colors')}</h3>
              <div className="editor-sheet-color-presets" role="group" aria-label={uiText('ui.schematic_color_presets')}>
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
                    { key: 'background', label: uiText('ui.background') },
                    { key: 'grid', label: uiText('ui.grid') },
                    { key: 'wire', label: uiText('ui.wire') },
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
                {uiText('ui.display_preference_saved_in_this_browser_not')}
              </p>
            </section>

            <section className="editor-settings-group">
              <h3>{uiText('ui.workspace_layout')}</h3>
              <label className="editor-settings-checkbox">
                <input
                  type="checkbox"
                  checked={activityExpanded}
                  onChange={(event) => setActivityExpanded(event.target.checked)}
                />
                <span>{uiText('ui.show_bottom_activity_timeline')}</span>
              </label>
              <p className="editor-settings-hint">
                {uiText('ui.when_hidden_you_can_reopen_it_anytime')}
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
              <h3>{uiText('ui.sync_changes')}</h3>
              <label className="editor-settings-checkbox">
                <input
                  type="checkbox"
                  checked={liveSync}
                  onChange={(event) => setLiveSync(event.target.checked)}
                />
                <span>{uiText('ui.automatically_load_changes_from_other_sessions')}</span>
              </label>
              <div className="editor-settings-sync-row">
                <p className="editor-settings-hint" role="status">
                  {projectSync?.status || uiText('ui.changes_sync_automatically_by_default_reload_manually')}
                </p>
                {projectSync ? (
                  <button
                    type="button"
                    className="ws-secondary editor-settings-reload-btn"
                    disabled={projectSync.busy}
                    onClick={projectSync.onReload}
                  >
                    <WorkspaceIcon name="refresh" size={14} />
                    <span>{uiText('ui.reload_now')}</span>
                  </button>
                ) : null}
              </div>
            </section>
            {desktop ? (
              <section className="editor-settings-group">
                <h3>{uiText('ui.cloud_auto_sync')}</h3>
                <label className="editor-settings-checkbox">
                  <input
                    type="checkbox"
                    checked={cloudAutoSync}
                    onChange={(event) => setCloudAutoSync(event.target.checked)}
                  />
                  <span>{uiText('ui.automatically_sync_linked_cloud_projects')}</span>
                </label>
                <p className="editor-settings-hint">
                  {uiText('ui.when_enabled_linked_projects_auto_pull_on')}
                </p>
              </section>
            ) : null}
          </div>
        )}
      </div>
    </WorkspaceDialog>
  );
}
