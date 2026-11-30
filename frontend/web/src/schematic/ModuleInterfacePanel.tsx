import { useState } from 'react';
import type { HierarchySummaryDto, ModulePortDto, SchematicModuleDto } from './types';

type Props = {
  open: boolean;
  module: SchematicModuleDto | null;
  hierarchy: HierarchySummaryDto | null;
  busy: boolean;
  canEdit: boolean;
  /// Why the backend refused the last edit, if it did.
  error: string | null;
  onDismissError: () => void;
  onRenameModule: (moduleId: string, name: string) => void;
  onAddPort: (moduleId: string, port: ModulePortDto) => void;
  onUpdatePort: (moduleId: string, portId: string, port: ModulePortDto) => void;
  onRemovePort: (moduleId: string, portId: string) => void;
  onConnectPort: (moduleId: string, portId: string, netName: string) => void;
  onDisconnectPort: (moduleId: string, portId: string, netName: string) => void;
  onAcceptInstanceVersion: (parentModuleId: string, instanceId: string, version: number) => void;
  onClose: () => void;
};

const DIRECTIONS: Array<ModulePortDto['direction']> = [
  'input',
  'output',
  'bidirectional',
  'power_in',
  'power_out',
  'passive',
];

const SIGNAL_TYPES: Array<ModulePortDto['signal_type']> = [
  'digital',
  'analog',
  'clock',
  'reset',
  'power',
  'ground',
  'unspecified',
];

/// A module's interface: its name and the ports other sheets connect to. The
/// backend refuses to change or drop a port that is still wired, so this offers
/// the edits and reports what it says rather than second-guessing it.
export function ModuleInterfacePanel(props: Props) {
  const [portId, setPortId] = useState('');
  const [portName, setPortName] = useState('');
  const [direction, setDirection] = useState<ModulePortDto['direction']>('input');
  const [signalType, setSignalType] = useState<ModulePortDto['signal_type']>('digital');
  const [required, setRequired] = useState(false);
  const [name, setName] = useState<string | null>(null);
  const [connectTo, setConnectTo] = useState<Record<string, string>>({});
  // Port whose attributes are being edited in place. Backend refuses to touch a
  // wired port, so the edit offers the fields and reports what it says.
  const [editingPortId, setEditingPortId] = useState<string | null>(null);
  const [editName, setEditName] = useState('');
  const [editDirection, setEditDirection] = useState<ModulePortDto['direction']>('input');
  const [editSignalType, setEditSignalType] = useState<ModulePortDto['signal_type']>('digital');
  const [editRequired, setEditRequired] = useState(false);

  if (!props.open || !props.module) {
    return null;
  }

  const module = props.module;
  // Instances placed from an older version of this interface: the sheet that
  // holds them has to say it has caught up.
  const staleInstances = (props.hierarchy?.instances ?? []).filter(
    (instance) =>
      instance.module_id === module.id
      && instance.expected_interface_version !== (module.interface_version ?? 1),
  );

  // Net each port is already on, read from the module's own nets.
  const netOfPort = new Map<string, string>();
  for (const net of module.nets) {
    for (const endpoint of net.endpoints) {
      if (endpoint.kind === 'module_port') {
        netOfPort.set(endpoint.port_id, net.name);
      }
    }
  }
  const netNames = module.nets.map((net) => net.name);

  const trimmedId = portId.trim();
  const canAdd =
    props.canEdit
    && !props.busy
    && /^[A-Za-z][A-Za-z0-9_-]*$/.test(trimmedId)
    && !module.ports.some((port) => port.id === trimmedId);

  return (
    <div className="schematic-check-panel" role="region" aria-label="Module interface">
      <header className="schematic-check-header">
        <span className="schematic-check-title">Module</span>
        <input
          className="schematic-module-name-input"
          value={name ?? module.name}
          disabled={!props.canEdit || props.busy}
          onChange={(event) => setName(event.target.value)}
          onBlur={() => {
            const next = (name ?? '').trim();
            if (next && next !== module.name) {
              props.onRenameModule(module.id, next);
            }
            setName(null);
          }}
          aria-label="Module name"
        />
        <button type="button" className="schematic-check-close" onClick={props.onClose} aria-label="Close module panel">
          ✕
        </button>
      </header>

      {props.error ? (
        <p className="schematic-check-error" onClick={props.onDismissError} role="alert">
          {props.error}
        </p>
      ) : null}

      {staleInstances.length > 0 ? (
        <div className="schematic-module-stale">
          {staleInstances.map((instance) => (
            <div key={instance.instance_id} className="schematic-module-stale-row">
              <span>
                {instance.refdes} は v{instance.expected_interface_version} 想定（現在 v
                {module.interface_version ?? 1}）
              </span>
              <button
                type="button"
                disabled={props.busy || !props.canEdit}
                onClick={() =>
                  props.onAcceptInstanceVersion(
                    instance.parent_module_id,
                    instance.instance_id,
                    module.interface_version ?? 1,
                  )
                }
              >
                受け入れる
              </button>
            </div>
          ))}
        </div>
      ) : null}

      <div className="schematic-module-port-list">
        {module.ports.length === 0 ? (
          <p className="schematic-check-clean">ポートなし</p>
        ) : (
          module.ports.map((port) => (
            <div key={port.id} className="schematic-module-port-row">
              {editingPortId === port.id ? (
                <div className="schematic-module-port-edit">
                  <input
                    value={editName}
                    placeholder="表示名"
                    disabled={!props.canEdit || props.busy}
                    onChange={(event) => setEditName(event.target.value)}
                    aria-label={`Name for ${port.id}`}
                  />
                  <select
                    value={editDirection}
                    disabled={!props.canEdit || props.busy}
                    onChange={(event) => setEditDirection(event.target.value as ModulePortDto['direction'])}
                    aria-label={`Direction for ${port.id}`}
                  >
                    {DIRECTIONS.map((value) => (
                      <option key={value} value={value}>
                        {value}
                      </option>
                    ))}
                  </select>
                  <select
                    value={editSignalType}
                    disabled={!props.canEdit || props.busy}
                    onChange={(event) => setEditSignalType(event.target.value as ModulePortDto['signal_type'])}
                    aria-label={`Signal type for ${port.id}`}
                  >
                    {SIGNAL_TYPES.map((value) => (
                      <option key={value} value={value}>
                        {value}
                      </option>
                    ))}
                  </select>
                  <label className="schematic-module-port-required">
                    <input
                      type="checkbox"
                      checked={editRequired}
                      disabled={!props.canEdit || props.busy}
                      onChange={(event) => setEditRequired(event.target.checked)}
                    />
                    required
                  </label>
                  <button
                    type="button"
                    disabled={!props.canEdit || props.busy || !editName.trim()}
                    onClick={() => {
                      props.onUpdatePort(module.id, port.id, {
                        ...port,
                        name: editName.trim() || port.name,
                        direction: editDirection,
                        signal_type: editSignalType,
                        required: editRequired,
                      });
                      setEditingPortId(null);
                    }}
                  >
                    保存
                  </button>
                  <button type="button" disabled={props.busy} onClick={() => setEditingPortId(null)}>
                    取消
                  </button>
                </div>
              ) : (
                <>
                  <span className="schematic-module-port-name">{port.name}</span>
                  <span className="schematic-module-port-meta">
                    {port.direction} / {port.signal_type}
                    {port.required ? ' / required' : ''}
                  </span>
                  {netOfPort.has(port.id) ? (
                    <span className="schematic-module-port-connected">
                      <span className="schematic-module-port-net">{netOfPort.get(port.id)}</span>
                      <button
                        type="button"
                        className="schematic-module-port-disconnect"
                        disabled={!props.canEdit || props.busy}
                        title="このポートをネットから切り離す（付け替えや削除の前段階）"
                        onClick={() =>
                          props.onDisconnectPort(module.id, port.id, netOfPort.get(port.id) ?? '')
                        }
                      >
                        切断
                      </button>
                    </span>
                  ) : (
                    <span className="schematic-module-port-connect">
                      <select
                        value={connectTo[port.id] ?? ''}
                        disabled={!props.canEdit || props.busy || netNames.length === 0}
                        aria-label={`Net for ${port.name}`}
                        onChange={(event) =>
                          setConnectTo((previous) => ({ ...previous, [port.id]: event.target.value }))
                        }
                      >
                        <option value="">未接続</option>
                        {netNames.map((netName) => (
                          <option key={netName} value={netName}>
                            {netName}
                          </option>
                        ))}
                      </select>
                      <button
                        type="button"
                        disabled={!props.canEdit || props.busy || !connectTo[port.id]}
                        onClick={() => props.onConnectPort(module.id, port.id, connectTo[port.id])}
                      >
                        接続
                      </button>
                    </span>
                  )}
                  <button
                    type="button"
                    className="schematic-module-port-edit-button"
                    disabled={props.busy || !props.canEdit}
                    title="ポート属性を編集（配線済みなら backend が拒否します）"
                    onClick={() => {
                      setEditingPortId(port.id);
                      setEditName(port.name);
                      setEditDirection(port.direction);
                      setEditSignalType(port.signal_type);
                      setEditRequired(port.required);
                    }}
                  >
                    編集
                  </button>
                  <button
                    type="button"
                    className="schematic-module-port-remove"
                    disabled={props.busy || !props.canEdit}
                    title="ポートを削除（配線済みなら backend が拒否します）"
                    onClick={() => props.onRemovePort(module.id, port.id)}
                  >
                    ✕
                  </button>
                </>
              )}
            </div>
          ))
        )}
      </div>

      <div className="schematic-module-port-form">
        <input
          value={portId}
          placeholder="port id (例: SIG)"
          disabled={!props.canEdit || props.busy}
          onChange={(event) => setPortId(event.target.value)}
          aria-label="Port id"
        />
        <input
          value={portName}
          placeholder="表示名（空ならidを使用）"
          disabled={!props.canEdit || props.busy}
          onChange={(event) => setPortName(event.target.value)}
          aria-label="Port name"
        />
        <select
          value={direction}
          disabled={!props.canEdit || props.busy}
          onChange={(event) => setDirection(event.target.value as ModulePortDto['direction'])}
          aria-label="Port direction"
        >
          {DIRECTIONS.map((value) => (
            <option key={value} value={value}>
              {value}
            </option>
          ))}
        </select>
        <select
          value={signalType}
          disabled={!props.canEdit || props.busy}
          onChange={(event) => setSignalType(event.target.value as ModulePortDto['signal_type'])}
          aria-label="Port signal type"
        >
          {SIGNAL_TYPES.map((value) => (
            <option key={value} value={value}>
              {value}
            </option>
          ))}
        </select>
        <label className="schematic-module-port-required">
          <input
            type="checkbox"
            checked={required}
            disabled={!props.canEdit || props.busy}
            onChange={(event) => setRequired(event.target.checked)}
          />
          required
        </label>
        <button
          type="button"
          disabled={!canAdd}
          onClick={() => {
            props.onAddPort(module.id, {
              id: trimmedId,
              name: portName.trim() || trimmedId,
              direction,
              signal_type: signalType,
              width: 1,
              required,
              description: null,
            });
            setPortId('');
            setPortName('');
          }}
        >
          ポート追加
        </button>
      </div>
    </div>
  );
}
