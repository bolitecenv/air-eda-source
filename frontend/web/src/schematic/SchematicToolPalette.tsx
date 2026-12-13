import { useState } from 'react';
import { toolbarIcons } from '../common/EditorToolbar';
import { useKeyBinding } from '../common/keyboard';
import { useText } from '../common/language';
import { ToolRail, type ToolRailItem } from '../common/ToolRail';
import type { ToolMode } from './schematicInteractionHelpers';

type Props = {
  toolMode: ToolMode;
  hierLabelPromptOpen: boolean;
  canEditCircuit: boolean;
  canEditLayout: boolean;
  busy: boolean;
  insideModule: boolean;
  hasSelectedComponents: boolean;
  showModulePanel: boolean;
  showSelectionFilter: boolean;
  onActivateTool: (tool: ToolMode) => void;
  onOpenHierarchicalLabel: () => void;
  onOpenAddParts: () => void;
  onOpenExtraction: () => void;
  onToggleModulePanel: () => void;
  onToggleSelectionFilter: () => void;
  onFitView: () => void;
};

/** The sheet's fixed tool palette rendered over the shared left ToolRail. */
export function SchematicToolPalette({
  toolMode,
  hierLabelPromptOpen,
  canEditCircuit,
  canEditLayout,
  busy,
  insideModule,
  hasSelectedComponents,
  showModulePanel,
  showSelectionFilter,
  onActivateTool,
  onOpenHierarchicalLabel,
  onOpenAddParts,
  onOpenExtraction,
  onToggleModulePanel,
  onToggleSelectionFilter,
  onFitView,
}: Props) {
  const t = useText();
  const [toolRailTab, setToolRailTab] = useState<'edit' | 'view'>('edit');
  const moveKey = useKeyBinding('schematic.move').toUpperCase();
  const wireKey = useKeyBinding('schematic.wire').toUpperCase();
  const labelKey = useKeyBinding('schematic.label').toUpperCase();
  const addPartKey = useKeyBinding('schematic.addPart').toUpperCase();
  const noConnectKey = useKeyBinding('schematic.noConnectTool').toUpperCase();
  const fitSheetKey = useKeyBinding('schematic.fit').toUpperCase();

  const editGroups: ToolRailItem[][] = [
    [
      {
        id: 'select',
        caption: t('選択', 'Select'),
        label: t('選択ツール', 'Select tool'),
        shortcut: 'Esc',
        icon: <path d="M5 4 L17 12 L11 13.5 L13 20 Z" fill="currentColor" />,
        active: toolMode === 'select',
        onSelect: () => onActivateTool('select'),
      },
      {
        id: 'move',
        caption: t('移動', 'Move'),
        label: t('移動ツール', 'Move tool'),
        shortcut: moveKey,
        icon: <path d="M12 3 L15 6 H13 V10 H17 V8 L20 11 L17 14 V12 H13 V16 H15 L12 19 L9 16 H11 V12 H7 V14 L4 11 L7 8 V10 H11 V6 H9 Z" fill="currentColor" />,
        active: toolMode === 'move',
        disabled: !canEditCircuit,
        onSelect: () => onActivateTool('move'),
      },
      {
        id: 'delete',
        caption: t('削除', 'Delete'),
        label: t('削除ツール', 'Delete tool'),
        icon: <path d="M8 7h8l-1 12H9L8 7zm2-3h4l1 2h4v2H5V6h4l1-2z" fill="currentColor" />,
        active: toolMode === 'delete',
        disabled: !canEditCircuit,
        onSelect: () => onActivateTool('delete'),
      },
    ],
    [
      {
        id: 'add_parts',
        caption: t('部品追加', 'Parts'),
        label: t('部品を追加', 'Add parts'),
        shortcut: addPartKey,
        icon: <path d="M12 5v14M5 12h14" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />,
        disabled: busy || !canEditCircuit,
        onSelect: onOpenAddParts,
      },
      {
        id: 'wire',
        caption: t('配線', 'Wire'),
        label: t('配線ツール', 'Wire tool'),
        shortcut: wireKey,
        icon: (
          <>
            <circle cx="4" cy="6" r="2.2" fill="currentColor" />
            <circle cx="20" cy="18" r="2.2" fill="currentColor" />
            <path d="M6 6 H12 V18 H18" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
          </>
        ),
        active: toolMode === 'wire',
        disabled: !canEditCircuit,
        onSelect: () => onActivateTool('wire'),
      },
      {
        id: 'label',
        caption: t('ラベル', 'Label'),
        label: t('ネットラベルツール', 'Net label tool'),
        shortcut: labelKey,
        icon: (
          <>
            <path d="M3 9 H14 L20 12 L14 15 H3 Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
            <circle cx="6" cy="12" r="1.4" fill="currentColor" />
          </>
        ),
        active: toolMode === 'label',
        disabled: !canEditCircuit,
        onSelect: () => onActivateTool('label'),
      },
      {
        id: 'noconnect',
        caption: t('未接続', 'No conn.'),
        label: t('未接続ツール', 'No connect tool'),
        shortcut: noConnectKey,
        icon: (
          <>
            <path d="M3 12 H9" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
            <path d="M10 6 L20 16 M20 6 L10 16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
          </>
        ),
        active: toolMode === 'noconnect',
        disabled: !canEditCircuit,
        onSelect: () => onActivateTool('noconnect'),
      },
    ],
    [
      {
        id: 'module',
        caption: t('モジュール', 'Module'),
        label: t('モジュールのインターフェース（ポート）', 'Module interface (ports)'),
        icon: toolbarIcons.module,
        active: showModulePanel,
        onSelect: onToggleModulePanel,
      },
      {
        id: 'hierlabel',
        caption: t('ポート', 'Port'),
        label: t('階層ラベルツール', 'Hierarchical label tool'),
        icon: (
          <>
            <rect x="3" y="7" width="6" height="10" fill="none" stroke="currentColor" strokeWidth="1.8" />
            <path d="M9 12 H15" stroke="currentColor" strokeWidth="1.8" fill="none" />
            <path d="M15 8 L20 12 L15 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
          </>
        ),
        active: toolMode === 'hierlabel' || hierLabelPromptOpen,
        disabled: !canEditCircuit || !insideModule,
        onSelect: onOpenHierarchicalLabel,
      },
      {
        id: 'extract',
        caption: t('切り出し', 'Extract'),
        label: t('選択した部品を切り出す', 'Extract selection'),
        icon: (
          <>
            <rect x="3" y="3" width="10" height="10" fill="none" stroke="currentColor" strokeWidth="1.6" strokeDasharray="2 2" />
            <rect x="13" y="13" width="8" height="8" rx="1" fill="none" stroke="currentColor" strokeWidth="1.8" />
            <path d="M8 8 L15.5 15.5 M11 15.5 H15.5 V11" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
          </>
        ),
        disabled: busy || !canEditCircuit || !hasSelectedComponents,
        onSelect: onOpenExtraction,
      },
    ],
    [
      {
        id: 'rect',
        caption: t('矩形', 'Box'),
        label: t('矩形ツール', 'Rectangle tool'),
        icon: <rect x="4" y="6" width="16" height="12" rx="1.5" fill="none" stroke="currentColor" strokeWidth="1.8" />,
        active: toolMode === 'rect',
        disabled: !canEditLayout,
        onSelect: () => onActivateTool('rect'),
      },
      {
        id: 'text',
        caption: t('文字', 'Text'),
        label: t('文字ツール', 'Text tool'),
        icon: <path d="M5 6h14M12 6v13M9 19h6" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />,
        active: toolMode === 'text',
        disabled: !canEditLayout,
        onSelect: () => onActivateTool('text'),
      },
    ],
  ];

  const viewGroups: ToolRailItem[][] = [
    [
      {
        id: 'selection_filter',
        caption: t('フィルタ', 'Filter'),
        label: t('選択フィルターパネルの表示切替', 'Toggle selection filter panel'),
        icon: <path d="M4 5 H20 L14 12 V19 L10 17 V12 Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />,
        active: showSelectionFilter,
        onSelect: onToggleSelectionFilter,
      },
      {
        id: 'fit_view',
        caption: t('全体', 'Fit'),
        label: t('シート全体を表示', 'Fit sheet to view'),
        shortcut: fitSheetKey,
        icon: <path d="M4 9 V4 H9 M15 4 H20 V9 M20 15 V20 H15 M9 20 H4 V15" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />,
        onSelect: onFitView,
      },
    ],
  ];

  return (
    <ToolRail
      label={t('回路図ツール', 'Schematic tools')}
      tabs={[
        { id: 'edit', label: t('編集', 'Edit'), active: toolRailTab === 'edit', onSelect: () => setToolRailTab('edit') },
        { id: 'view', label: t('表示', 'View'), active: toolRailTab === 'view', onSelect: () => setToolRailTab('view') },
      ]}
      groups={toolRailTab === 'edit' ? editGroups : viewGroups}
    />
  );
}
