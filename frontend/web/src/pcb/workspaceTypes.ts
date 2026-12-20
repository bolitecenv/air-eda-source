import type { AnalysisViewRequest } from '../analysis/analysisResults';
import type { PcbControllerParams } from './types';
import type { SharedSelectionItem } from '../common/sharedSelection';

export type PcbWorkspaceProps = PcbControllerParams & {
  readOnly?: boolean;
  guest?: boolean;
  onRequireAuth?: (opts?: { reason?: string; next?: string }) => void;
  mode?: 'edit' | 'analysis';
  analysisViewRequest?: AnalysisViewRequest | null;
  onAnalysisViewHandled?: (id: string) => void;
  onEditBoard?: () => void;
  onReadyDelete: (callback: () => void) => void;
  /// Cross-probe: show this part on its schematic sheet.
  onShowInSchematic?: (part: { componentId: string; componentPath?: string; refdes: string }) => void;
  /// Cross-probe from the schematic: select these parts, bring them into view
  /// and pulse them.
  focusRequest?: { partIds: string[]; items?: Array<{ kind: 'trace' | 'via'; id: string }>; nonce: number } | null;
  onFocusHandled?: () => void;
  /// Every change of what is selected, for sharing with an AI agent.
  /** `activeSide` is the board side being worked on; null on an inner layer. */
  onSelectionChange?: (items: SharedSelectionItem[], activeSide: 'front' | 'back' | null) => void;
};
