import { useText } from '../common/language';
/// Turning a selection of parts into a module, and an instance of it in their
/// place.
///
/// The operator names the module and asks for a preview before anything is
/// changed: which parts move, which nets become internal to it, and which
/// become ports on its boundary. Extraction rewrites the sheet, so what it is
/// about to do is shown first and confirmed second.

import { useEffect, useState } from 'react';
import type { ModuleExtractionPreviewDto, ModulePortDto } from './types';

async function errorMessage(response: Response): Promise<string> {
  const text = await response.text();
  try { return (JSON.parse(text) as { error?: string }).error ?? text; }
  catch { return text; }
}

type Props<TProject> = {
  open: boolean;
  projectId: string;
  /// The module the selection currently lives in — the parent of the new one.
  activeModuleId: string | null;
  selectedComponentIds: string[];
  onClose: () => void;
  onConfirmed: (project: TProject, moduleId: string) => void;
};

export function ModuleExtractionDialog<TProject>(props: Props<TProject>) {
  const uiText = useText();
  const [moduleId, setModuleId] = useState('module-new');
  const [moduleName, setModuleName] = useState('New Module');
  const [instanceRefdes, setInstanceRefdes] = useState('M1');
  const [preview, setPreview] = useState<ModuleExtractionPreviewDto | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [portTypes, setPortTypes] = useState<Record<string, Pick<ModulePortDto, 'direction' | 'signal_type'>>>({});
  const [previewSignature, setPreviewSignature] = useState('');

  function request() {
    return {
      parent_module_id: props.activeModuleId,
      component_ids: props.selectedComponentIds,
      module_id: moduleId.trim(),
      module_name: moduleName.trim(),
      instance_id: `inst-${moduleId.trim()}`,
      instance_refdes: instanceRefdes.trim(),
      port_types: portTypes,
    };
  }

  async function refreshPreview() {
    setBusy(true);
    setError(null);
    try {
      const submitted = request();
      const response = await fetch(`/api/v1/projects/${props.projectId}/modules/extraction-preview`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(submitted),
      });
      if (!response.ok) {
        throw new Error(await errorMessage(response));
      }
      setPreview(await response.json() as ModuleExtractionPreviewDto);
      setPreviewSignature(JSON.stringify(submitted));
    } catch (cause) {
      setPreview(null);
      setError((cause as Error).message);
    } finally {
      setBusy(false);
    }
  }

  // Opening the dialog is itself the request to see what would happen, so the
  // preview is there to read rather than a button-press away.
  useEffect(() => {
    if (!props.open) {
      return;
    }
    void refreshPreview();
    // Re-previewed on demand from here on; the draft fields change as they are
    // typed and re-fetching per keystroke would be a request per character.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.open]);

  async function confirm() {
    if (!preview || previewSignature !== JSON.stringify(request())) return;
    setBusy(true);
    try {
      const response = await fetch(`/api/v1/projects/${props.projectId}/changesets`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          id: `extract-${Date.now()}`,
          author: 'web',
          rationale: 'extract selected components into module',
          created_at: new Date().toISOString(),
          operations: [{ op: 'extract_module', request: { ...request(), expected_fingerprint: preview.source_fingerprint } }],
        }),
      });
      if (!response.ok) {
        throw new Error(await errorMessage(response));
      }
      const result = await response.json() as { project: TProject };
      close();
      props.onConfirmed(result.project, moduleId.trim());
    } catch (cause) {
      setPreview(null);
      setError((cause as Error).message);
    } finally {
      setBusy(false);
    }
  }

  function close() {
    setPreview(null);
    setPortTypes({});
    setError(null);
    props.onClose();
  }

  if (!props.open) {
    return null;
  }

  return (
    <div className="schematic-label-prompt schematic-extraction-dialog" role="dialog" aria-label="Create module preview">
      <strong>子シートへの分割</strong>
      <label>
        Module ID <input value={moduleId} onChange={(event) => { setModuleId(event.target.value); setPreview(null); }} />
      </label>
      <label>
        Module name <input value={moduleName} onChange={(event) => { setModuleName(event.target.value); setPreview(null); }} />
      </label>
      <label>
        Instance refdes <input value={instanceRefdes} onChange={(event) => { setInstanceRefdes(event.target.value); setPreview(null); }} />
      </label>
      <button type="button" onClick={() => void refreshPreview()} disabled={busy}>Preview</button>
      <button type="button" onClick={close}>Cancel</button>
      {preview ? (
        <div>
          <p>Moving: {preview.selected_components.join(', ')}</p>
          <p>Internal nets: {preview.internal_nets.join(', ') || 'None'}</p>
          <p>{uiText('配線', 'Route')} {preview.moved_wires} 本を移動・{preview.split_wires} 本を境界で分割、ラベル {preview.moved_labels} 個を移動します。</p>
          <p>全ピンの接続を比較済み（接続あり {preview.verified_pin_nets} ピン）。基板形状を保ち、部品 {preview.remapped_board_parts} 個の参照を引き継ぎます。</p>
          <p>
            Boundary ports:{' '}
            {preview.boundary_nets.map((net) => `${net.name} -> ${net.port.name}`).join(', ') || 'None'}
          </p>
          {preview.boundary_nets.map(({ name, port }) => (
            <div className="schematic-extraction-port" key={name}>
              <span>{name}</span>{' '}
              <select aria-label={`${name} direction`} disabled={busy} value={portTypes[name]?.direction ?? port.direction}
                onChange={(event) => setPortTypes((types) => ({ ...types, [name]: { signal_type: types[name]?.signal_type ?? port.signal_type, direction: event.target.value as ModulePortDto['direction'] } }))}>
                {['input', 'output', 'bidirectional', 'power_in', 'power_out', 'passive'].map((value) => <option key={value}>{value}</option>)}
              </select>{' '}
              <select aria-label={`${name} signal type`} disabled={busy} value={portTypes[name]?.signal_type ?? port.signal_type}
                onChange={(event) => setPortTypes((types) => ({ ...types, [name]: { direction: types[name]?.direction ?? port.direction, signal_type: event.target.value as ModulePortDto['signal_type'] } }))}>
                {['digital', 'analog', 'clock', 'reset', 'power', 'ground', 'unspecified'].map((value) => <option key={value}>{value}</option>)}
              </select>
            </div>
          ))}
          {previewSignature !== JSON.stringify(request()) ? <p>変更したポートの種類を Preview で再確認してください。</p> : null}
          {/* An extraction the validator has objected to is not offered: the
              preview is there to be read first, and confirming past a known
              problem would leave the sheet in the state it warned about. */}
          <button
            type="button"
            onClick={() => void confirm()}
            disabled={busy || previewSignature !== JSON.stringify(request()) || preview.validation_issues.length > 0 || !preview.connectivity_preserved || !preview.board_geometry_preserved}
          >
            Confirm extraction
          </button>
        </div>
      ) : null}
      {error ? <p role="alert">{error}</p> : null}
    </div>
  );
}
