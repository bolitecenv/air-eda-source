import { useKeyBinding } from '../common/keyboard';
import type { ToolMode } from './useCanvasInteraction';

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
  const moveKey = useKeyBinding('schematic.move');
  return (
    <aside className="schematic-side-nav">
      <div className="schematic-tool-group">
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon ${toolMode === 'select' ? 'schematic-tool-button-active' : ''}`}
          aria-label="Select tool"
          title="Select"
          onClick={() => onActivateTool('select')}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M5 4 L17 12 L11 13.5 L13 20 Z" fill="currentColor" />
          </svg>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon ${toolMode === 'move' ? 'schematic-tool-button-active' : ''}`}
          aria-label="Move tool"
          title={`Move (${moveKey.toUpperCase()})`}
          aria-pressed={toolMode === 'move'}
          onClick={() => onActivateTool('move')}
          disabled={!canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M12 3 L15 6 H13 V10 H17 V8 L20 11 L17 14 V12 H13 V16 H15 L12 19 L9 16 H11 V12 H7 V14 L4 11 L7 8 V10 H11 V6 H9 Z" fill="currentColor" />
          </svg>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon ${toolMode === 'wire' ? 'schematic-tool-button-active' : ''}`}
          aria-label="Wire tool"
          title="Wire"
          onClick={() => onActivateTool('wire')}
          disabled={!canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <circle cx="4" cy="6" r="2.2" fill="currentColor" />
            <circle cx="20" cy="18" r="2.2" fill="currentColor" />
            <path d="M6 6 H12 V18 H18" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon ${toolMode === 'label' ? 'schematic-tool-button-active' : ''}`}
          aria-label="Net label tool"
          title="Net Label — ピンをクリックしてネット名を付ける"
          onClick={() => onActivateTool('label')}
          disabled={!canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M3 9 H14 L20 12 L14 15 H3 Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
            <circle cx="6" cy="12" r="1.4" fill="currentColor" />
          </svg>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon ${toolMode === 'hierlabel' || hierLabelPromptOpen ? 'schematic-tool-button-active' : ''}`}
          aria-label="Hierarchical label tool"
          title={insideModule
            ? 'Hierarchical Label — 名前を付けて手に持ち、シートをクリックして配置'
            : 'Hierarchical Label — モジュール内でのみ使用できます'}
          onClick={onOpenHierarchicalLabel}
          disabled={!canEditCircuit || !insideModule}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <rect x="3" y="7" width="6" height="10" fill="none" stroke="currentColor" strokeWidth="1.8" />
            <path d="M9 12 H15" stroke="currentColor" strokeWidth="1.8" fill="none" />
            <path d="M15 8 L20 12 L15 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
          </svg>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon ${toolMode === 'noconnect' ? 'schematic-tool-button-active' : ''}`}
          aria-label="No connect tool"
          title="No Connect（Q）— 未使用ピンをクリックして × を付ける"
          onClick={() => onActivateTool('noconnect')}
          disabled={!canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M3 12 H9" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
            <path d="M10 6 L20 16 M20 6 L10 16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
          </svg>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon ${toolMode === 'rect' ? 'schematic-tool-button-active' : ''}`}
          aria-label="Rectangle tool"
          title="Rectangle — ドラッグで囲み枠を描く（回路には影響しません）"
          onClick={() => onActivateTool('rect')}
          disabled={!canEditLayout}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <rect x="4" y="6" width="16" height="12" rx="1.5" fill="none" stroke="currentColor" strokeWidth="1.8" />
          </svg>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon ${toolMode === 'text' ? 'schematic-tool-button-active' : ''}`}
          aria-label="Text tool"
          title="Text — クリックした位置に注記を書く（回路には影響しません）"
          onClick={() => onActivateTool('text')}
          disabled={!canEditLayout}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M5 6h14M12 6v13M9 19h6" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
          </svg>
        </button>
        <button
          type="button"
          className={`schematic-tool-button schematic-tool-button-icon ${toolMode === 'delete' ? 'schematic-tool-button-active' : ''}`}
          aria-label="Delete tool"
          title="Delete"
          onClick={() => onActivateTool('delete')}
          disabled={!canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M8 7h8l-1 12H9L8 7zm2-3h4l1 2h4v2H5V6h4l1-2z" fill="currentColor" />
          </svg>
        </button>
        <button
          type="button"
          className="schematic-tool-button schematic-tool-button-icon"
          aria-label="Add parts"
          title="Add Parts"
          onClick={onOpenAddParts}
          disabled={busy || !canEditCircuit}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <path d="M12 5v14M5 12h14" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
          </svg>
        </button>
        <button
          type="button"
          className="schematic-tool-button schematic-tool-button-icon"
          title="Extract — 選択した部品をモジュールに切り出す"
          aria-label="Extract selection"
          onClick={onOpenExtraction}
          disabled={busy || !canEditCircuit || !hasSelectedComponents}
        >
          <svg viewBox="0 0 24 24" className="schematic-tool-svg" role="img" aria-hidden="true">
            <rect x="3" y="3" width="10" height="10" fill="none" stroke="currentColor" strokeWidth="1.6" strokeDasharray="2 2" />
            <rect x="13" y="13" width="8" height="8" rx="1" fill="none" stroke="currentColor" strokeWidth="1.8" />
            <path d="M8 8 L15.5 15.5 M11 15.5 H15.5 V11" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </button>
      </div>
    </aside>
  );
}
