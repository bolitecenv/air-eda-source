import type { ReactNode } from 'react';

export type ToolRailItem = {
  id: string;
  label: string;
  /// Shown in the tooltip and as a small key cap on the button.
  shortcut?: string;
  /// A word shown under the icon. The label stays the accessible name.
  caption?: string;
  /// Contents of a 24×24 SVG, drawn in `currentColor`.
  icon: ReactNode;
  /// A tool that stays on (aria-pressed); actions leave this undefined.
  active?: boolean;
  disabled?: boolean;
  /// Extra class for a one-off colour (the PCB pour button).
  className?: string;
  /// Small badge shown on the top-right corner of the button.
  badge?: string | number;
  onSelect: () => void;
};

export type ToolRailTab = {
  id: string;
  label: string;
  active: boolean;
  onSelect: () => void;
};

/// The editors' column of tool buttons, floating over the canvas's left edge.
/// One group per kind of tool, separated by a rule.
export function ToolRail({ groups, label, tabs }: { groups: ToolRailItem[][]; label: string; tabs?: ToolRailTab[] }) {
  return (
    <nav className="tool-rail" aria-label={label}>
      {tabs && tabs.length > 0 ? (
        <div className="tool-rail-tabs" role="tablist" aria-label={label}>
          {tabs.map((tab) => (
            <button
              key={tab.id}
              type="button"
              role="tab"
              aria-selected={tab.active}
              className={`tool-rail-tab${tab.active ? ' tool-rail-tab-active' : ''}`}
              onClick={tab.onSelect}
            >
              {tab.label}
            </button>
          ))}
        </div>
      ) : null}
      {groups.filter((group) => group.length > 0).map((group, index) => (
        <div key={index} className="tool-rail-group">
          {group.map((item) => (
            <button
              key={item.id}
              type="button"
              className={`tool-rail-button${item.active ? ' tool-rail-button-active' : ''}${item.caption ? ' tool-rail-button-captioned' : ''}${item.className ? ` ${item.className}` : ''}`}
              aria-label={item.label}
              aria-pressed={item.active === undefined ? undefined : item.active}
              title={item.shortcut ? `${item.label}（${item.shortcut}）` : item.label}
              disabled={item.disabled}
              onClick={item.onSelect}
            >
              <svg viewBox="0 0 24 24" className="tool-rail-icon" aria-hidden="true">{item.icon}</svg>
              {item.badge !== undefined ? <span className="tool-rail-badge" aria-hidden="true">{item.badge}</span> : null}
              {item.caption ? <span className="tool-rail-caption" aria-hidden="true">{item.caption}</span> : null}
              {item.shortcut ? <span className="tool-rail-key" aria-hidden="true">{item.shortcut}</span> : null}
            </button>
          ))}
        </div>
      ))}
    </nav>
  );
}
