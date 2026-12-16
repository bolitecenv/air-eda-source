import { describeFailure } from '../common/messages';
import type { LocalizedMessage } from '../common/language';
import type { Dispatch, SetStateAction } from 'react';
import type { ChangeSetDraft, SchematicNetLine, SchematicPoint, SchematicProjectDto } from './types';
import type { useChangeSets } from './useChangeSets';
import type { useSchematicSheet } from './useSchematicSheet';

type Params = {
  projectId: string;
  circuitModuleId?: string | null;
  onChildCircuitCommitted?: (moduleId: string) => void | Promise<void>;
  setProject: Dispatch<SetStateAction<SchematicProjectDto | null>>;
  setSheetRevision: Dispatch<SetStateAction<number>>;
  setBusy: (busy: boolean) => void;
  setStatus: (status: LocalizedMessage) => void;
  changeSets: Pick<ReturnType<typeof useChangeSets>, 'apply' | 'draft' | 'send'>;
  sheet: Pick<ReturnType<typeof useSchematicSheet>, 'pinAnchors'>;
  allSchematicNetLines: SchematicNetLine[];
  selectedNetLineKey: string | null;
  setSelectedNetLineKey: Dispatch<SetStateAction<string | null>>;
  setSelectedPins: Dispatch<SetStateAction<string[]>>;
};

export type SchematicWireEditIntent =
  | { kind: 'move_segment'; segment_index: number; coordinate: number }
  | { kind: 'insert_detour'; x: number; y: number }
  | { kind: 'remove_segment'; segment_index: number };

/** Module-scoped circuit commands; layout and selection history stay with the controller. */
export function createSchematicWireCommands({
    projectId, circuitModuleId, onChildCircuitCommitted, setProject,
    setSheetRevision, setBusy, setStatus, changeSets,
    sheet, allSchematicNetLines, selectedNetLineKey, setSelectedNetLineKey,
    setSelectedPins,
}: Params) {
  function deleteSelectedNetLine() {
    if (!selectedNetLineKey) {
      return false;
    }

    void deleteNetLineByKey(selectedNetLineKey);
    return true;
  }

  /// A displayed wire is an authored geometric object, so deleting it removes
  /// that object and lets connectivity be derived from what remains.
  async function deleteNetLineByKey(lineKey: string) {
    if (!lineKey) {
      return;
    }

    const line = allSchematicNetLines.find((candidate) => candidate.key === lineKey);
    if (!line?.authored) {
      setStatus({ ja: 'この配線は幾何情報を持たないため削除できません', en: 'Cannot delete a wire with no geometry.' });
      return;
    }

    const moduleId = circuitModuleId ?? 'module-top';
    setBusy(true);
    setStatus({ ja: `配線を削除中: ${line.name || lineKey}`, en: `Deleting wire: ${line.name || lineKey}` });
    try {
      await changeSets.apply(`remove drawn wire ${lineKey}`, [{
        op: 'remove_schematic_wire',
        module_id: moduleId,
        wire_id: lineKey,
      }]);
      setSelectedNetLineKey(null);
      setStatus({ ja: `配線を削除しました: ${line.name || lineKey}`, en: `Wire deleted: ${line.name || lineKey}` });
    } catch (error) {
      setStatus({ ja: `配線の削除に失敗: ${describeFailure('ja', error)}`, en: `Could not delete the wire: ${describeFailure('en', error)}` });
    } finally {
      setBusy(false);
    }
  }

  function findNetNameForPin(pin: string): string | null {
    // The sheet endpoint is the authoritative current module projection.
    // In particular, do not consult the app's flat project cache here: a
    // child-sheet wire command may have refreshed this DTO before that cache.
    return sheet.pinAnchors.find((anchor) => anchor.pin === pin)?.net_name ?? null;
  }

  async function commitWireCommand(command: unknown) {
    const response = await fetch(`/api/v1/projects/${projectId}/schematic/wire-commit`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ module_id: circuitModuleId ?? 'module-top', command }),
    });
    if (!response.ok) {
      throw new Error(`wire command failed: ${response.status} ${await response.text()}`);
    }
    const result = await response.json() as { project: SchematicProjectDto; applied_changeset_id: string };
    setProject(result.project);
    setSheetRevision((previous) => previous + 1);
    // A child sheet is projected from hierarchy navigation's module cache.
    // Wire commands return the root project, so refresh that projection before
    // the canvas reads pin/net state from a stale activeModule.
    if (circuitModuleId) {
      await onChildCircuitCommitted?.(circuitModuleId);
    }
    return result;
  }

  /// Commit gesture intent atomically. The server generates the wire id,
  /// canonicalizes geometry, applies its ChangeSet, records history and saves.
  async function addSchematicWire(points: SchematicPoint[]) {
    if (points.length < 2) {
      return false;
    }
    setBusy(true);
    setStatus({ ja: '配線を保存中', en: 'Saving wire…' });
    try {
      const data = await commitWireCommand({ kind: 'add', points });
      setSelectedPins([]);
      setStatus({ ja: `配線完了 (${data.applied_changeset_id})`, en: `Wire saved (${data.applied_changeset_id})` });
      return true;
    } catch (error) {
      setStatus({ ja: `配線の保存に失敗: ${describeFailure('ja', error)}`, en: `Could not save the wire: ${describeFailure('en', error)}` });
      return false;
    } finally {
      setBusy(false);
    }
  }

  /// Ask the server to apply a semantic edit to the stored route. The browser
  /// never derives replacement vertices for a bend, detour or removed run.
  async function editSchematicWire(wireId: string, intent: SchematicWireEditIntent) {
    setBusy(true);
    setStatus({ ja: '配線形状を更新中', en: 'Updating wire geometry…' });
    try {
      const data = await commitWireCommand({ kind: 'edit', wire_id: wireId, intent });
      setStatus({ ja: `配線形状を更新しました (${data.applied_changeset_id})`, en: `Wire geometry updated (${data.applied_changeset_id})` });
      return true;
    } catch (error) {
      setStatus({ ja: `配線形状の更新に失敗: ${describeFailure('ja', error)}`, en: `Could not update the wire geometry: ${describeFailure('en', error)}` });
      return false;
    } finally {
      setBusy(false);
    }
  }

  /// Labels are circuit commands, not client-composed layout plus wire edits.
  /// The server re-resolves the pointer/pin intent and atomically saves any
  /// visible attachment wire with the label itself.
  async function placeSchematicLabel(
    name: string,
    at: SchematicPoint | null,
    pin: string | null,
  ): Promise<boolean> {
    setBusy(true);
    setStatus({ ja: 'ネットラベルを配置中', en: 'Placing net label…' });
    try {
      await commitWireCommand({ kind: 'place_label', name, at, pin });
      setStatus({ ja: `ネットラベル: ${name}`, en: `Net label: ${name}` });
      return true;
    } catch (error) {
      setStatus({ ja: `ネットラベル配置に失敗: ${describeFailure('ja', error)}`, en: `Could not place the net label: ${describeFailure('en', error)}` });
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function placeHierarchicalLabel(
    name: string,
    at: SchematicPoint | null,
    pin: string | null,
  ): Promise<boolean> {
    setBusy(true);
    setStatus({ ja: '階層ラベルを配置中', en: 'Placing hierarchical label…' });
    try {
      await commitWireCommand({ kind: 'place_hier_label', name, at, pin });
      setStatus({ ja: `階層ラベル: ${name}`, en: `Hierarchical label: ${name}` });
      return true;
    } catch (error) {
      setStatus({ ja: `階層ラベル配置に失敗: ${describeFailure('ja', error)}`, en: `Could not place the hierarchical label: ${describeFailure('en', error)}` });
      return false;
    } finally {
      setBusy(false);
    }
  }

  /// Label tool: name the net a pin belongs to. An existing name joins that net
  /// (so two pins with the same label are connected, as on a KiCad sheet); an
  /// empty name removes the pin from its net.
  async function labelPin(pin: string, netName: string) {
    const name = netName.trim();
    const previous = findNetNameForPin(pin);
    if (name === (previous ?? '')) {
      return;
    }

    setBusy(true);
    setStatus(name ? { ja: `ラベル設定中: ${pin} → ${name}`, en: `Setting label: ${pin} → ${name}` } : { ja: `ラベル解除中: ${pin}`, en: `Removing label: ${pin}` });
    const operations: ChangeSetDraft['operations'] = [
      { op: 'set_pin_net' as const, net_name: name, pin },
    ];

    // New labels are persisted as `netlabel:*` objects at their electrical
    // point (and, if offset, an authored wire). This legacy helper remains for
    // clearing an old pin-bound label while an already-open editor finishes its
    // migration; it must not create another label-stub presentation path.

    const draft = changeSets.draft(
      name ? `label ${pin} as ${name}` : `clear label on ${pin}`,
      operations,
    );

    try {
      await changeSets.send(draft);
      setStatus(name ? { ja: `ラベル: ${pin} → ${name}`, en: `Label: ${pin} → ${name}` } : { ja: `ラベルを解除: ${pin}`, en: `Label removed: ${pin}` });
    } catch (error) {
      setStatus({ ja: `ラベル設定に失敗: ${describeFailure('ja', error)}`, en: `Could not set the label: ${describeFailure('en', error)}` });
    } finally {
      setBusy(false);
    }
  }

  async function reconnectLabelPin(oldPin: string, newPin: string, netName: string): Promise<boolean> {
    const name = netName.trim();
    if (!name || oldPin === newPin) return false;

    const [oldComponentId, ...oldPinParts] = oldPin.split(':');
    const [newComponentId, ...newPinParts] = newPin.split(':');
    const operations: ChangeSetDraft['operations'] = circuitModuleId
      ? [{
        op: 'reconnect_module_component_pin',
        module_id: circuitModuleId,
        net_name: name,
        old_component_id: oldComponentId,
        old_pin: oldPinParts.join(':') || '1',
        new_component_id: newComponentId,
        new_pin: newPinParts.join(':') || '1',
      }]
      : [
        { op: 'set_pin_net', net_name: '', pin: oldPin },
        { op: 'set_pin_net', net_name: name, pin: newPin },
      ];

    setBusy(true);
    setStatus({ ja: `ラベル再接続中: ${name} → ${newPin}`, en: `Reconnecting label: ${name} → ${newPin}` });
    try {
      await changeSets.apply(`move label ${name} from ${oldPin} to ${newPin}`, operations);
      setStatus({ ja: `ラベル再接続: ${name} → ${newPin}`, en: `Label reconnected: ${name} → ${newPin}` });
      return true;
    } catch (error) {
      setStatus({ ja: `ラベル再接続に失敗: ${describeFailure('ja', error)}`, en: `Could not reconnect the label: ${describeFailure('en', error)}` });
      return false;
    } finally {
      setBusy(false);
    }
  }

  return {
    deleteSelectedNetLine, deleteNetLineByKey, findNetNameForPin, addSchematicWire,
    editSchematicWire, placeSchematicLabel, placeHierarchicalLabel, labelPin,
    reconnectLabelPin,
  };
}
