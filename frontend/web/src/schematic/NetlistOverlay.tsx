import type { NetlistEntry } from './netlistModel';

type Props = {
  open: boolean;
  entries: NetlistEntry[];
  openedNames: string[];
  onClose: () => void;
  onToggleOpen: (name: string) => void;
};

export function NetlistOverlay(props: Props) {
  if (!props.open) {
    return null;
  }

  return (
    <div className="overlay-backdrop" onClick={props.onClose}>
      <div className="overlay-panel schematic-netlist-overlay" onClick={(event) => event.stopPropagation()}>
        <div className="overlay-header">
          <h3>Netlist</h3>
          <button className="overlay-close" onClick={props.onClose}>
            ✕
          </button>
        </div>
        <div className="overlay-content">
          {props.entries.length === 0 ? (
            <p className="empty-state">No nets yet</p>
          ) : (
            <div className="schematic-netlist-layout">
              <aside className="schematic-netlist-sidebar" aria-label="Net list">
                {props.entries.map((entry) => {
                  const opened = props.openedNames.includes(entry.name);
                  return (
                    <button
                      key={entry.name}
                      type="button"
                      className={`schematic-netlist-nav-item ${opened ? 'schematic-netlist-nav-item-open' : ''}`}
                      onClick={() => props.onToggleOpen(entry.name)}
                    >
                      <span className="schematic-netlist-nav-arrow">{opened ? 'v' : '>'}</span>
                      <span className="schematic-netlist-nav-name">{entry.name}</span>
                      <span className="schematic-netlist-nav-count">{entry.pinCount}</span>
                    </button>
                  );
                })}
              </aside>

              <div className="schematic-netlist-detail">
                {props.openedNames.length === 0 ? (
                  <p className="empty-state">Select a net from the left list</p>
                ) : (
                  props.entries
                    .filter((entry) => props.openedNames.includes(entry.name))
                    .map((entry) => (
                      <section key={entry.name} className="schematic-netlist-card">
                        <header>
                          <span className="schematic-netlist-name">{entry.name}</span>
                          <span className="schematic-netlist-count">{entry.pinCount} pins</span>
                        </header>
                        {entry.connections.length === 0 ? (
                          <p className="status">Connection details are not available yet.</p>
                        ) : (
                          <ul className="schematic-netlist-connection-list">
                            {entry.connections.map((connection, index) => (
                              <li key={`${entry.name}-conn-${index}`}>
                                <span>{connection.from}</span>
                                <span className="schematic-netlist-conn-arrow">{'->'}</span>
                                <span>{connection.to}</span>
                              </li>
                            ))}
                          </ul>
                        )}
                        <details className="schematic-netlist-raw-pins">
                          <summary>All pins</summary>
                          <ul>
                            {entry.resolvedPins.map((pin, index) => (
                              <li key={`${entry.name}-pin-${pin.token}-${index}`}>{pin.label}</li>
                            ))}
                          </ul>
                        </details>
                      </section>
                    ))
                )}
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
