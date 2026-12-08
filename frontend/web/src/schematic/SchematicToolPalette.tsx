import { useKeyBinding } from '../common/keyboard';
import { useText } from '../common/language';
import type { ToolMode } from './schematicInteractionHelpers';

type Props = {
  toolMode: ToolMode;
  hierLabelPromptOpen: boolean;
  canEditCircuit: boolean;
  canEditLayout: boolean;
  busy: boolean;
  insideModule: boolean;
  hasSelectedComponents: boolean;
  onActivateTool: (tool: ToolMode) => void;
  onOpenHierarchicalLabel: () => void;
  onOpenAddParts: () => void;
  onOpenExtraction: () => void;
};

/** The sheet's fixed tool palette. Its state and commands belong to the
 * workspace; this component only owns their visible affordances. */
export function SchematicToolPalette({
  toolMode,
  hierLabelPromptOpen,
  canEditCircuit,
  canEditLayout,
  busy,
  insideModule,
  hasSelectedComponents,
  onActivateTool,
  onOpenHierarchicalLabel,
  onOpenAddParts,
  onOpenExtraction,
}: Props) {
  const t = useText();
  const moveKey = useKeyBinding('schematic.move').toUpperCase();
  const wireKey = useKeyBinding('schematic.wire').toUpperCase();
  const labelKey = useKeyBinding('schematic.label').toUpperCase();
  const addPartKey = useKeyBinding('schematic.addPart').toUpperCase();
  const noConnectKey = useKeyBinding('schematic.noConnectTool').toUpperCase();
  return (
    <aside className="schematic-side-nav" aria-label={t('回路図ツール', 'Schematic tools')}>
      <div className="schematic-tool-group">
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned ${toolMode === 'select' ? 'schematic-tool-button-active' : ''}`}
          aria-pressed={toolMode === 'select'}
          aria-label={t('選択ツール', 'Select tool')}
          title={`${t('選択', 'Select')} (Esc)`}
          onClick={() => onActivateTool('select')}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M5 4 L17 12 L11 13.5 L13 20 Z" fill="currentColor" />
          </svg>
          <span className="tool-rail-caption">{t('選択', 'Select')}</span>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned ${toolMode === 'move' ? 'schematic-tool-button-active' : ''}`}
          aria-pressed={toolMode === 'move'}
          aria-label={t('移動ツール', 'Move tool')}
          title={`${t('移動', 'Move')} (${moveKey})`}
          onClick={() => onActivateTool('move')}
          disabled={!canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M12 3 L15 6 H13 V10 H17 V8 L20 11 L17 14 V12 H13 V16 H15 L12 19 L9 16 H11 V12 H7 V14 L4 11 L7 8 V10 H11 V6 H9 Z" fill="currentColor" />
          </svg>
          <span className="tool-rail-caption">{t('移動', 'Move')}</span>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned ${toolMode === 'wire' ? 'schematic-tool-button-active' : ''}`}
          aria-pressed={toolMode === 'wire'}
          aria-label={t('配線ツール', 'Wire tool')}
          title={`${t('配線', 'Wire')} (${wireKey})`}
          onClick={() => onActivateTool('wire')}
          disabled={!canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <circle cx="4" cy="6" r="2.2" fill="currentColor" />
            <circle cx="20" cy="18" r="2.2" fill="currentColor" />
            <path d="M6 6 H12 V18 H18" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          <span className="tool-rail-caption">{t('配線', 'Wire')}</span>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned ${toolMode === 'label' ? 'schematic-tool-button-active' : ''}`}
          aria-pressed={toolMode === 'label'}
          aria-label={t('ネットラベルツール', 'Net label tool')}
          title={`${t('ピンをクリックしてネット名を付ける', 'Click a pin to name its net')} (${labelKey})`}
          onClick={() => onActivateTool('label')}
          disabled={!canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M3 9 H14 L20 12 L14 15 H3 Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
            <circle cx="6" cy="12" r="1.4" fill="currentColor" />
          </svg>
          <span className="tool-rail-caption">{t('ラベル', 'Label')}</span>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned ${toolMode === 'hierlabel' || hierLabelPromptOpen ? 'schematic-tool-button-active' : ''}`}
          aria-pressed={toolMode === 'hierlabel' || hierLabelPromptOpen}
          aria-label={t('階層ラベルツール', 'Hierarchical label tool')}
          title={insideModule
            ? t('名前を付けてシートをクリックして配置', 'Name the port, then click the sheet to place it')
            : t('モジュール内でのみ使用できます', 'Available inside modules')}
          onClick={onOpenHierarchicalLabel}
          disabled={!canEditCircuit || !insideModule}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <rect x="3" y="7" width="6" height="10" fill="none" stroke="currentColor" strokeWidth="1.8" />
            <path d="M9 12 H15" stroke="currentColor" strokeWidth="1.8" fill="none" />
            <path d="M15 8 L20 12 L15 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
          </svg>
          <span className="tool-rail-caption">{t('階層ラベル', 'Port')}</span>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned ${toolMode === 'noconnect' ? 'schematic-tool-button-active' : ''}`}
          aria-pressed={toolMode === 'noconnect'}
          aria-label={t('未接続ツール', 'No connect tool')}
          title={`${t('未使用ピンに × を付ける', 'Mark an unused pin as unconnected')} (${noConnectKey})`}
          onClick={() => onActivateTool('noconnect')}
          disabled={!canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M3 12 H9" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
            <path d="M10 6 L20 16 M20 6 L10 16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
          </svg>
          <span className="tool-rail-caption">{t('未接続', 'No conn.')}</span>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned ${toolMode === 'rect' ? 'schematic-tool-button-active' : ''}`}
          aria-pressed={toolMode === 'rect'}
          aria-label={t('矩形ツール', 'Rectangle tool')}
          title={t('ドラッグして囲み枠を描く', 'Drag to draw a rectangle')}
          onClick={() => onActivateTool('rect')}
          disabled={!canEditLayout}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <rect x="4" y="6" width="16" height="12" rx="1.5" fill="none" stroke="currentColor" strokeWidth="1.8" />
          </svg>
          <span className="tool-rail-caption">{t('矩形', 'Box')}</span>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned ${toolMode === 'text' ? 'schematic-tool-button-active' : ''}`}
          aria-pressed={toolMode === 'text'}
          aria-label={t('文字ツール', 'Text tool')}
          title={t('クリックした位置に注記を書く', 'Click to place a note')}
          onClick={() => onActivateTool('text')}
          disabled={!canEditLayout}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M5 6h14M12 6v13M9 19h6" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
          </svg>
          <span className="tool-rail-caption">{t('文字', 'Text')}</span>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned ${toolMode === 'delete' ? 'schematic-tool-button-active' : ''}`}
          aria-pressed={toolMode === 'delete'}
          aria-label={t('削除ツール', 'Delete tool')}
          title={t('削除', 'Delete')}
          onClick={() => onActivateTool('delete')}
          disabled={!canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M8 7h8l-1 12H9L8 7zm2-3h4l1 2h4v2H5V6h4l1-2z" fill="currentColor" />
          </svg>
          <span className="tool-rail-caption">{t('削除', 'Delete')}</span>
        </button>
        <button
          type="button"
          className="schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned"
          aria-label={t('部品を追加', 'Add parts')}
          title={`${t('部品を追加', 'Add parts')} (${addPartKey})`}
          onClick={onOpenAddParts}
          disabled={busy || !canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M12 5v14M5 12h14" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
          </svg>
          <span className="tool-rail-caption">{t('部品追加', 'Parts')}</span>
        </button>
        <button
          type="button"
          className="schematic-tool-button schematic-tool-button-icon tool-rail-button-captioned"
          title={t('選択した部品をモジュールに切り出す', 'Extract the selected parts into a module')}
          aria-label={t('選択した部品を切り出す', 'Extract selection')}
          onClick={onOpenExtraction}
          disabled={busy || !canEditCircuit || !hasSelectedComponents}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <rect x="3" y="3" width="10" height="10" fill="none" stroke="currentColor" strokeWidth="1.6" strokeDasharray="2 2" />
            <rect x="13" y="13" width="8" height="8" rx="1" fill="none" stroke="currentColor" strokeWidth="1.8" />
            <path d="M8 8 L15.5 15.5 M11 15.5 H15.5 V11" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          <span className="tool-rail-caption">{t('切り出し', 'Extract')}</span>
        </button>
      </div>
    </aside>
  );
}
