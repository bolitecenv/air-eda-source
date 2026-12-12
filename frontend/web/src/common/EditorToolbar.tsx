import type { ReactNode } from 'react';

/// The editors' command bar: a thin strip docked across the top of the
/// canvas, like the toolbar of any desktop CAD tool. Commands that act on the
/// whole document (undo, sheet setup, checks, views) live here; the tools you
/// draw with stay in the rail on the canvas's left edge.
export function EditorToolbar({ label, children }: { label: string; children: ReactNode }) {
  return (
    <nav className="editor-toolbar" aria-label={label}>
      {children}
    </nav>
  );
}

/// A run of related commands, set off from its neighbours by a rule.
/// `compact` groups drop to icons first when the bar runs short of width.
export function ToolbarGroup({ children, label, compact }: { children: ReactNode; label?: string; compact?: boolean }) {
  return (
    <div
      className={`editor-toolbar-group${compact ? ' editor-toolbar-group-compact' : ''}`}
      role={label ? 'group' : undefined}
      aria-label={label}
    >
      {children}
    </div>
  );
}

/// Pushes the groups after it to the bar's right end.
export function ToolbarSpacer() {
  return <span className="editor-toolbar-spacer" aria-hidden="true" />;
}

export type ToolbarButtonProps = {
  id?: string;
  label: string;
  /// Contents of a 24×24 SVG, drawn in `currentColor`.
  icon: ReactNode;
  /// Draw only the icon; the label becomes the accessible name and tooltip.
  iconOnly?: boolean;
  /// A panel or view this button keeps open (aria-pressed); actions leave it undefined.
  active?: boolean;
  disabled?: boolean;
  title?: string;
  onClick: () => void;
  /// Trailing content on the label's line: a note or count badges.
  children?: ReactNode;
};

export function ToolbarButton(props: ToolbarButtonProps) {
  return (
    <button
      type="button"
      id={props.id}
      className={`editor-toolbar-button${props.iconOnly ? ' editor-toolbar-button-icon-only' : ''}${props.active ? ' editor-toolbar-button-active' : ''}`}
      aria-label={props.iconOnly ? props.label : undefined}
      aria-pressed={props.active === undefined ? undefined : props.active}
      title={props.title ?? props.label}
      disabled={props.disabled}
      onClick={props.onClick}
    >
      <svg viewBox="0 0 24 24" className="editor-toolbar-icon" aria-hidden="true">{props.icon}</svg>
      {props.iconOnly ? null : <span className="editor-toolbar-label">{props.label}</span>}
      {props.children}
    </button>
  );
}

const stroke = {
  fill: 'none',
  stroke: 'currentColor',
  strokeWidth: 1.8,
  strokeLinecap: 'round' as const,
  strokeLinejoin: 'round' as const,
};

/// Icons shared by both editors' toolbars.
export const toolbarIcons = {
  undo: <path d="M9 14 L4 9 L9 4 M4 9 H14 A6 6 0 0 1 14 21 H11" {...stroke} />,
  redo: <path d="M15 14 L20 9 L15 4 M20 9 H10 A6 6 0 0 0 10 21 H13" {...stroke} />,
  hierarchy: <path d="M4 4 H10 V9 H4 Z M14 15 H20 V20 H14 Z M7 9 V17.5 H14" {...stroke} />,
  plus: <path d="M12 5 V19 M5 12 H19" {...stroke} />,
  sheet: <path d="M6 3 H14 L19 8 V21 H6 Z M14 3 V8 H19" {...stroke} />,
  module: <path d="M7 5 H17 V19 H7 Z M3 9 H7 M3 15 H7 M17 12 H21" {...stroke} />,
  check: <path d="M12 3.5 A8.5 8.5 0 1 1 11.99 3.5 Z M8 12.5 L11 15.5 L16 9.5" {...stroke} />,
  rules: <path d="M3 8 H21 V16 H3 Z M7 8 V11 M11 8 V12.5 M15 8 V11 M19 8 V12.5" {...stroke} />,
  netlist: (
    <>
      <path d="M10 6 H20 M10 12 H20 M10 18 H20" {...stroke} />
      <circle cx="5" cy="6" r="1.6" fill="currentColor" />
      <circle cx="5" cy="12" r="1.6" fill="currentColor" />
      <circle cx="5" cy="18" r="1.6" fill="currentColor" />
    </>
  ),
  /// A pulse train: circuit simulation.
  waveform: <path d="M3 17 H7 V7 H12 V17 H17 V7 H21" {...stroke} />,
  footprint: <path d="M8 5 H16 V19 H8 Z M4 8 H8 M4 12 H8 M4 16 H8 M16 8 H20 M16 12 H20 M16 16 H20" {...stroke} />,
  tag: <path d="M4 4 H12 L20 12 L12 20 L4 12 Z M8 8 H8.01" {...stroke} />,
  sync: <path d="M20 11 A8 8 0 0 0 5.6 6.6 L4 8.5 M4 4 V8.5 H8.5 M4 13 A8 8 0 0 0 18.4 17.4 L20 15.5 M20 20 V15.5 H15.5" {...stroke} />,
  autoPlace: <path d="M4 4 H10 V10 H4 Z M14 4 H20 V10 H14 Z M4 14 H10 V20 H4 Z M14 17 H20 M17 14 V20" {...stroke} />,
  cleanup: <path d="M15 4 L20 9 L12 17 H5 L4 15 L15 4 Z M10 9 L15 14 M4 20 H20" {...stroke} />,
  load: <path d="M12 4 V15 M7.5 10.5 L12 15 L16.5 10.5 M4 15 V20 H20 V15" {...stroke} />,
  save: <path d="M12 15 V4 M7.5 8.5 L12 4 L16.5 8.5 M4 15 V20 H20 V15" {...stroke} />,
  layers: <path d="M12 4 L21 9 L12 14 L3 9 Z M3 14 L12 19 L21 14" {...stroke} />,
  view2d: (
    <>
      <rect x="2.5" y="4" width="19" height="16" rx="2.5" {...stroke} />
      <text x="12" y="15.2" textAnchor="middle" fontSize="9.5" fontWeight="700" fontFamily="ui-sans-serif, system-ui, sans-serif" fill="currentColor" stroke="none">2D</text>
    </>
  ),
  cube: <path d="M12 3 L20 7.5 V16.5 L12 21 L4 16.5 V7.5 Z M4 7.5 L12 12 L20 7.5 M12 12 V21" {...stroke} />,
  preview: (
    <path
      d="M2.5 12 C5.5 7 8.5 5.5 12 5.5 C15.5 5.5 18.5 7 21.5 12 C18.5 17 15.5 18.5 12 18.5 C8.5 18.5 5.5 17 2.5 12 Z M12 9 A3 3 0 1 1 11.99 9 Z"
      {...stroke}
    />
  ),
  seeThrough: (
    <>
      <rect x="3" y="3" width="12" height="12" rx="1.5" {...stroke} />
      <rect x="9" y="9" width="12" height="12" rx="1.5" {...stroke} fill="currentColor" fillOpacity="0.3" />
    </>
  ),
  setup: (
    <>
      <path d="M4 7 H13 M19 7 H20 M4 17 H5 M11 17 H20" {...stroke} />
      <circle cx="16" cy="7" r="2.5" {...stroke} />
      <circle cx="8" cy="17" r="2.5" {...stroke} />
    </>
  ),
};
