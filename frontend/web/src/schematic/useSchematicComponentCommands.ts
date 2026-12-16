import { localized } from '../common/catalog';
import { describeFailure } from '../common/messages';
import { useMemo, useState } from 'react';
import type { ChangeSetDraft } from './types';
import type { SymbolGraphic } from './symbolGraphics';
import { parseSymbolRef } from './symbolGraphics';
import { componentIdFromSymbolRef } from './useSchematicLibrary';
import { defaultComponentValue, nextComponentIndex } from './componentValues';
import type { SchematicComponentCommandContext } from './componentCommandTypes';

type Params = SchematicComponentCommandContext & {
  symbolGraphics: Record<string, SymbolGraphic>;
  selectedComponentId: string | null;
  selectedComponentIds: string[];
  setSelectedComponentId: (id: string | null) => void;
  setSelectedComponentIds: (ids: string[]) => void;
  setSelectedPins: (pins: string[]) => void;
};

const MODULE_INSTANCE_PREFIX = 'module-instance:';

/** Edits component identity and properties through module-scoped changesets. */
export function useSchematicComponentCommands({
  project, componentCount, moduleParentId, changeSets, setBusy, setStatus, symbolGraphics,
  selectedComponentId, selectedComponentIds, setSelectedComponentId, setSelectedComponentIds,
  setSelectedPins,
}: Params) {
  const [draftChangeSet, setDraftChangeSet] = useState<ChangeSetDraft | null>(null);
  async function deleteSelectedComponent(explicitTargets?: string[]) {
    const targets = explicitTargets && explicitTargets.length > 0
      ? explicitTargets
      : selectedComponentIds.length > 0
        ? selectedComponentIds
        : selectedComponentId
          ? [selectedComponentId]
          : [];
    if (targets.length === 0) {
      setStatus(localized('ui.select_a_component_to_delete'));
      return;
    }

    const components = project?.schematic.components ?? [];

    const operations: Array<
      | { op: 'remove_component'; component_id: string; occurrence?: number }
      | { op: 'remove_module_instance'; parent_module_id: string; instance_id: string }
    > = [];

    // A placed module is an instance in the parent module, not a component.
    // The backend refuses to remove one whose ports are still wired, so no
    // check is repeated here.
    const instanceTargets = targets.filter((target) => target.startsWith(MODULE_INSTANCE_PREFIX));
    if (instanceTargets.length > 0 && moduleParentId) {
      for (const target of instanceTargets) {
        operations.push({
          op: 'remove_module_instance',
          parent_module_id: moduleParentId,
          instance_id: target.slice(MODULE_INSTANCE_PREFIX.length),
        });
      }
    }

    if (targets.some((target) => target.startsWith('symbol-unit:'))) {
      setStatus(localized('ui.merge_the_units_into_one_symbol_before'));
      return;
    }

    const grouped = new Map<string, number[]>();
    for (const target of targets) {
      if (target.startsWith(MODULE_INSTANCE_PREFIX)) {
        continue;
      }
      const match = target.match(/^(.+)#(\d+)$/);
      if (match) {
        const componentId = match[1];
        const instanceIndex = Number(match[2]);
        const picked = components[instanceIndex];
        if (!picked || picked.id !== componentId) {
          continue;
        }
        const occurrence = components
          .slice(0, instanceIndex + 1)
          .filter((component) => component.id === componentId).length - 1;
        const list = grouped.get(componentId) ?? [];
        list.push(occurrence);
        grouped.set(componentId, list);
      } else {
        const list = grouped.get(target) ?? [];
        if (list.length === 0) {
          list.push(-1);
        }
        grouped.set(target, list);
      }
    }

    for (const [componentId, occurrences] of grouped.entries()) {
      const sorted = [...occurrences].sort((a, b) => b - a);
      for (const occurrence of sorted) {
        operations.push({
          op: 'remove_component',
          component_id: componentId,
          ...(occurrence >= 0 ? { occurrence } : {}),
        });
      }
    }

    if (operations.length === 0) {
      setStatus(localized('ui.the_selected_component_was_not_found'));
      return;
    }

    const deleteChangeSet = changeSets.draft(`delete selected components (${operations.length})`, operations);

    setBusy(true);
    setStatus(localized('ui.deleting_components_0', operations.length));


    try {
      const data = await changeSets.send(deleteChangeSet);
      setSelectedComponentId(null);
      setSelectedComponentIds([]);
      setSelectedPins([]);
      setStatus(localized('ui.components_deleted_0_1', operations.length, data.applied_changeset_id));
    } catch (error) {
      setStatus(localized('ui.error_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
    } finally {
      setBusy(false);
    }
  }

  async function deleteComponentById(componentId: string) {
    if (!componentId) {
      return;
    }

    await deleteSelectedComponent([componentId]);
  }

  function prepareAddComponentDraft() {
    const nextIndex = nextComponentIndex(project, componentCount);
    const componentId = `cmp-${nextIndex}`;
    const refdes = `R${nextIndex}`;

    const draft = changeSets.draft('reviewed add component proposal', [
      {
        op: 'add_component',
        component: {
          id: componentId,
          refdes,
          value: '10k',
          footprint_ref: 'R_0603',
        },
      },
    ]);

    setDraftChangeSet(draft);
    setStatus(localized('ui.draft_created_0', draft.id));
  }

  async function applyDraftChangeSet() {
    if (!draftChangeSet) {
      setStatus(localized('ui.create_a_change_set_draft_first'));
      return;
    }

    setBusy(true);
    setStatus(localized('ui.applying_the_reviewed_change_set'));


    try {
      const data = await changeSets.send(draftChangeSet);
      setDraftChangeSet(null);
      setStatus(localized('ui.applied_0', data.applied_changeset_id));
    } catch (error) {
      setStatus(localized('ui.error_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
    } finally {
      setBusy(false);
    }
  }

  async function assignFootprintToComponents(componentIds: string[], footprintRef: string) {
    const ids = Array.from(new Set(componentIds.map((id) => id.trim()).filter(Boolean)));
    if (ids.length === 0) {
      setStatus(localized('ui.no_target_component_was_found'));
      return;
    }

    const normalizedFootprint = footprintRef.trim();
    if (!normalizedFootprint) {
      setStatus(localized('ui.enter_a_footprint_ref'));
      return;
    }

    const assignChangeSet = changeSets.draft(
      ids.length === 1
        ? `assign footprint ${normalizedFootprint} to ${ids[0]}`
        : `assign footprint ${normalizedFootprint} to ${ids.length} components`,
      ids.map((id) => ({
        op: 'replace_part' as const,
        target_component_id: id,
        replacement: {
          footprint_ref: normalizedFootprint,
        },
      })),
    );

    setBusy(true);
    setStatus(
      ids.length === 1
        ? localized('ui.assigning_footprint_0_1', ids[0], normalizedFootprint)
        : localized('ui.assigning_footprints_0_1', ids.length, normalizedFootprint),
    );


    try {
      await changeSets.send(assignChangeSet);
      setStatus(
        ids.length === 1
          ? localized('ui.footprint_assigned_0_1', ids[0], normalizedFootprint)
          : localized('ui.footprints_assigned_0_1', ids.length, normalizedFootprint),
      );
    } catch (error) {
      setStatus(localized('ui.error_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
    } finally {
      setBusy(false);
    }
  }

  async function assignFootprintToComponent(componentId: string, footprintRef: string) {
    await assignFootprintToComponents([componentId], footprintRef);
  }

  /// Change the fields the properties dialog edits. Only fields that differ are
  /// sent, and a blank footprint is not sent at all: `replace_part` can set a
  /// footprint but not clear one.
  async function updateComponentProperties(
    componentId: string,
    changes: { value?: string; footprint_ref?: string },
  ): Promise<boolean> {
    const replacement: { value?: string; footprint_ref?: string } = {};
    if (changes.value !== undefined) {
      replacement.value = changes.value;
    }
    const footprint = changes.footprint_ref?.trim();
    if (footprint) {
      replacement.footprint_ref = footprint;
    }
    if (Object.keys(replacement).length === 0) {
      return true;
    }

    const draft = changeSets.draft(`edit properties of ${componentId}`, [
      { op: 'replace_part', target_component_id: componentId, replacement },
    ]);
    setBusy(true);
    setStatus(localized('ui.updating_properties_0', componentId));
    try {
      await changeSets.send(draft);
      setStatus(localized('ui.properties_updated_0', componentId));
      return true;
    } catch (error) {
      setStatus(localized('ui.error_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
      return false;
    } finally {
      setBusy(false);
    }
  }

  /// Parts still carrying the library id as their Value — everything placed
  /// before `defaultComponentValue` existed. Only a Value that is exactly that
  /// id (plus any unit suffix) is offered: anything else was typed by someone.
  const staleValueFixes = useMemo(() => {
    const fixes: Array<{ id: string; refdes: string; from: string; to: string }> = [];
    for (const component of project?.schematic.components ?? []) {
      const symbolRef = component.symbol_ref?.trim();
      if (!symbolRef) continue;
      const { base, unit } = parseSymbolRef(symbolRef);
      const shortName = base.includes(':') ? base.split(':').pop() ?? base : base;
      const suffix = unit != null ? ` (U${unit})` : '';
      if (component.value !== `${shortName}${suffix}`) continue;
      const graphic = symbolGraphics[componentIdFromSymbolRef(base) ?? base] ?? symbolGraphics[base];
      if (!graphic) continue;
      const prefix = component.refdes.replace(/[0-9]+$/, '').trim();
      const next = defaultComponentValue(graphic, prefix, shortName);
      if (next === shortName) continue;
      fixes.push({ id: component.id, refdes: component.refdes, from: component.value, to: `${next}${suffix}` });
    }
    return fixes;
  }, [project, symbolGraphics]);

  async function applyStaleValueFixes(): Promise<boolean> {
    const fixes = staleValueFixes;
    if (fixes.length === 0) return true;
    const draft = changeSets.draft(
      `replace library-id values on ${fixes.length} components`,
      fixes.map((fix) => ({
        op: 'replace_part' as const,
        target_component_id: fix.id,
        replacement: { value: fix.to },
      })),
    );
    setBusy(true);
    setStatus(localized('ui.cleaning_up_values_0', fixes.length));
    try {
      await changeSets.send(draft);
      setStatus(localized('ui.values_updated_0', fixes.length));
      return true;
    } catch (error) {
      setStatus(localized('ui.error_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function assignSymbolToComponent(componentId: string, symbolRef: string) {
    const trimmedId = componentId.trim();
    if (!trimmedId) {
      setStatus(localized('ui.no_target_component_was_found'));
      return;
    }

    const normalizedSymbol = symbolRef.trim();
    if (!normalizedSymbol) {
      setStatus(localized('ui.enter_a_symbol_ref'));
      return;
    }

    const assignChangeSet = changeSets.draft(`assign symbol ${normalizedSymbol} to ${trimmedId}`, [
      {
        op: 'replace_part',
        target_component_id: trimmedId,
        replacement: {
          symbol_ref: normalizedSymbol,
        },
      },
    ]);

    setBusy(true);
    setStatus(localized('ui.assigning_symbol_0_1', trimmedId, normalizedSymbol));


    try {
      await changeSets.send(assignChangeSet);
      setStatus(localized('ui.symbol_assigned_0_1', trimmedId, normalizedSymbol));
    } catch (error) {
      setStatus(localized('ui.error_0', (locale: import('../common/messages').Language) => [describeFailure(locale, error)]));
    } finally {
      setBusy(false);
    }
  }

  return {
    draftChangeSet, setDraftChangeSet, deleteSelectedComponent, deleteComponentById,
    prepareAddComponentDraft, applyDraftChangeSet, assignFootprintToComponents,
    assignFootprintToComponent, updateComponentProperties, staleValueFixes, applyStaleValueFixes,
    assignSymbolToComponent,
  };
}
