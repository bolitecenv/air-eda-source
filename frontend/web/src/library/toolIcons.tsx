import type { ReactNode } from 'react';
import type { Tool } from './libraryEditorConfig';

const stroke = { fill: 'none', stroke: 'currentColor', strokeWidth: 1.8, strokeLinecap: 'round', strokeLinejoin: 'round' } as const;

/// Icons for the symbol / footprint tool rail, drawn on a 24×24 grid like the
/// PCB editor's.
export const TOOL_ICONS: Record<Tool, ReactNode> = {
  select: <path d="M6 3 L6 19 L10 15 L13 21 L15.5 20 L12.5 14 H18 Z" fill="currentColor" />,
  move: <path d="M12 3 L15 6 H13 V10 H17 V8 L20 11 L17 14 V12 H13 V16 H15 L12 19 L9 16 H11 V12 H7 V14 L4 11 L7 8 V10 H11 V6 H9 Z" fill="currentColor" />,
  // A pin: the connection end (open circle) and its stub.
  pin: (
    <>
      <circle cx="5" cy="12" r="2.4" {...stroke} />
      <path d="M7.4 12 H17" {...stroke} />
      <path d="M17 6 V18" {...stroke} strokeWidth={2.4} />
    </>
  ),
  pad: (
    <>
      <rect x="4" y="5" width="7" height="14" rx="2" fill="currentColor" />
      <rect x="13" y="5" width="7" height="14" rx="2" fill="currentColor" opacity="0.55" />
    </>
  ),
  line: <path d="M4 18 L10 8 L15 14 L20 6" {...stroke} />,
  rect: <rect x="4" y="6" width="16" height="12" rx="0.5" {...stroke} />,
  circle: <circle cx="12" cy="12" r="7.5" {...stroke} />,
  polygon: <path d="M12 4 L20 10 L17 20 H7 L4 10 Z" {...stroke} />,
  delete: (
    <>
      <path d="M4 7 H20 M9 7 V4.5 H15 V7 M6.5 7 L7.5 20 H16.5 L17.5 7" {...stroke} />
      <path d="M10 11 V16 M14 11 V16" {...stroke} />
    </>
  ),
};

/// "Fit to view": four corner marks.
export const FIT_ICON: ReactNode = (
  <path d="M4 9 V4 H9 M15 4 H20 V9 M20 15 V20 H15 M9 20 H4 V15" {...stroke} />
);
