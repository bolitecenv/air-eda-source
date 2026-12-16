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
  showSelectionFilter: boolean;
  onActivateTool: (tool: ToolMode) => void;
  onOpenHierarchicalLabel: () => void;
  onOpenAddParts: () => void;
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
  showSelectionFilter,
  onActivateTool,
  onOpenHierarchicalLabel,
  onOpenAddParts,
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
        caption: t('ui.select'),
        label: t('ui.select_tool'),
        shortcut: 'Esc',
        icon: <path d="M5 4 L17 12 L11 13.5 L13 20 Z" fill="currentColor" />,
        active: toolMode === 'select',
        onSelect: () => onActivateTool('select'),
      },
      {
        id: 'move',
        caption: t('ui.move'),
        label: t('ui.move_tool'),
        shortcut: moveKey,
        icon: <path d="M12 3 L15 6 H13 V10 H17 V8 L20 11 L17 14 V12 H13 V16 H15 L12 19 L9 16 H11 V12 H7 V14 L4 11 L7 8 V10 H11 V6 H9 Z" fill="currentColor" />,
        active: toolMode === 'move',
        disabled: !canEditCircuit,
        onSelect: () => onActivateTool('move'),
      },
      {
        id: 'delete',
        caption: t('ui.delete'),
        label: t('ui.delete_tool'),
        icon: <path d="M8 7h8l-1 12H9L8 7zm2-3h4l1 2h4v2H5V6h4l1-2z" fill="currentColor" />,
        active: toolMode === 'delete',
        disabled: !canEditCircuit,
        onSelect: () => onActivateTool('delete'),
      },
    ],
    [
      {
        id: 'add_parts',
        caption: t('ui.parts_3'),
        label: t('ui.add_parts'),
        shortcut: addPartKey,
        icon: <path d="M12 5v14M5 12h14" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />,
        disabled: busy || !canEditCircuit,
        onSelect: onOpenAddParts,
      },
      {
        id: 'wire',
        caption: t('ui.wire'),
        label: t('ui.wire_tool'),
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
        caption: t('ui.label'),
        label: t('ui.net_label_tool'),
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
        caption: t('ui.no_conn'),
        label: t('ui.no_connect_tool'),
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
        caption: t('ui.module'),
        label: t('ui.draw_module_box_drag_to_create'),
        icon: toolbarIcons.module,
        active: toolMode === 'module',
        disabled: !canEditCircuit,
        onSelect: () => onActivateTool('module'),
      },
      {
        id: 'hierlabel',
        caption: t('ui.port'),
        label: t('ui.hierarchical_label_tool'),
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
    ],
    [
      {
        id: 'rect',
        caption: t('ui.box'),
        label: t('ui.rectangle_tool'),
        icon: <rect x="4" y="6" width="16" height="12" rx="1.5" fill="none" stroke="currentColor" strokeWidth="1.8" />,
        active: toolMode === 'rect',
        disabled: !canEditLayout,
        onSelect: () => onActivateTool('rect'),
      },
      {
        id: 'text',
        caption: t('ui.text_2'),
        label: t('ui.text_tool'),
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
        caption: t('ui.filter'),
        label: t('ui.toggle_selection_filter_panel'),
        icon: <path d="M4 5 H20 L14 12 V19 L10 17 V12 Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />,
        active: showSelectionFilter,
        onSelect: onToggleSelectionFilter,
      },
      {
        id: 'fit_view',
        caption: t('ui.fit'),
        label: t('ui.fit_sheet_to_view'),
        shortcut: fitSheetKey,
        icon: <path d="M4 9 V4 H9 M15 4 H20 V9 M20 15 V20 H15 M9 20 H4 V15" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />,
        onSelect: onFitView,
      },
    ],
  ];

  return (
    <ToolRail
      label={t('ui.schematic_tools')}
      tabs={[
        { id: 'edit', label: t('ui.edit'), active: toolRailTab === 'edit', onSelect: () => setToolRailTab('edit') },
        { id: 'view', label: t('ui.view'), active: toolRailTab === 'view', onSelect: () => setToolRailTab('view') },
      ]}
      groups={toolRailTab === 'edit' ? editGroups : viewGroups}
    />
  );
}
