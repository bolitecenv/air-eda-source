import { localized } from '../common/catalog';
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
      setStatus(localized('ui.cannot_delete_a_wire_with_no_geometry'));
      return;
    }

    const moduleId = circuitModuleId ?? 'module-top';
    setBusy(true);
    setStatus(localized('ui.deleting_wire_0', line.name || lineKey));
    try {
      await changeSets.apply(`remove drawn wire ${lineKey}`, [{
        op: 'remove_schematic_wire',
        module_id: moduleId,
        wire_id: lineKey,
      }]);
      setSelectedNetLineKey(null);
      setStatus(localized('ui.wire_deleted_0', line.name || lineKey));
    } catch (error) {
      setStatus(localized('ui.could_not_delete_the_wire_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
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
    setStatus(localized('ui.saving_wire'));
    try {
      const data = await commitWireCommand({ kind: 'add', points });
      setSelectedPins([]);
      setStatus(localized('ui.wire_saved_0', data.applied_changeset_id));
      return true;
    } catch (error) {
      setStatus(localized('ui.could_not_save_the_wire_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
      return false;
    } finally {
      setBusy(false);
    }
  }

  /// Ask the server to apply a semantic edit to the stored route. The browser
  /// never derives replacement vertices for a bend, detour or removed run.
  async function editSchematicWire(wireId: string, intent: SchematicWireEditIntent) {
    setBusy(true);
    setStatus(localized('ui.updating_wire_geometry'));
    try {
      const data = await commitWireCommand({ kind: 'edit', wire_id: wireId, intent });
      setStatus(localized('ui.wire_geometry_updated_0', data.applied_changeset_id));
      return true;
    } catch (error) {
      setStatus(localized('ui.could_not_update_the_wire_geometry_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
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
    setStatus(localized('ui.placing_net_label'));
    try {
      await commitWireCommand({ kind: 'place_label', name, at, pin });
      setStatus(localized('ui.net_label_0', name));
      return true;
    } catch (error) {
      setStatus(localized('ui.could_not_place_the_net_label_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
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
    setStatus(localized('ui.placing_hierarchical_label'));
    try {
      await commitWireCommand({ kind: 'place_hier_label', name, at, pin });
      setStatus(localized('ui.hierarchical_label_0', name));
      return true;
    } catch (error) {
      setStatus(localized('ui.could_not_place_the_hierarchical_label_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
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
    setStatus(name ? localized('ui.setting_label_0_1', pin, name) : localized('ui.removing_label_0', pin));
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
      setStatus(name ? localized('ui.label_0_1', pin, name) : localized('ui.label_removed_0', pin));
    } catch (error) {
      setStatus(localized('ui.could_not_set_the_label_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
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
    setStatus(localized('ui.reconnecting_label_0_1', name, newPin));
    try {
      await changeSets.apply(`move label ${name} from ${oldPin} to ${newPin}`, operations);
      setStatus(localized('ui.label_reconnected_0_1', name, newPin));
      return true;
    } catch (error) {
      setStatus(localized('ui.could_not_reconnect_the_label_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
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
