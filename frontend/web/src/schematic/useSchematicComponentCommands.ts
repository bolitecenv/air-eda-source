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
      setStatus({ ja: '削除する部品を選択してください', en: 'Select a component to delete.' });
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
      setStatus({ ja: '部品全体を削除するには「ユニット分割」で表示を1つにまとめてから削除してください。', en: 'Merge the units into one symbol before deleting the entire component.' });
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
      setStatus({ ja: '選択部品が見つかりません', en: 'The selected component was not found.' });
      return;
    }

    const deleteChangeSet = changeSets.draft(`delete selected components (${operations.length})`, operations);

    setBusy(true);
    setStatus({ ja: `部品削除中: ${operations.length}件`, en: `Deleting components: ${operations.length}` });


    try {
      const data = await changeSets.send(deleteChangeSet);
      setSelectedComponentId(null);
      setSelectedComponentIds([]);
      setSelectedPins([]);
      setStatus({ ja: `削除完了: ${operations.length}件 (${data.applied_changeset_id})`, en: `Components deleted: ${operations.length} (${data.applied_changeset_id})` });
    } catch (error) {
      setStatus({ ja: `エラー: ${describeFailure('ja', error)}`, en: `Error: ${describeFailure('en', error)}` });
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
    setStatus({ ja: `下書き作成: ${draft.id}`, en: `Draft created: ${draft.id}` });
  }

  async function applyDraftChangeSet() {
    if (!draftChangeSet) {
      setStatus({ ja: '先にChangeSet下書きを作成してください', en: 'Create a change set draft first.' });
      return;
    }

    setBusy(true);
    setStatus({ ja: 'レビュー済みChangeSetを適用中...', en: 'Applying the reviewed change set…' });


    try {
      const data = await changeSets.send(draftChangeSet);
      setDraftChangeSet(null);
      setStatus({ ja: `適用完了: ${data.applied_changeset_id}`, en: `Applied: ${data.applied_changeset_id}` });
    } catch (error) {
      setStatus({ ja: `エラー: ${describeFailure('ja', error)}`, en: `Error: ${describeFailure('en', error)}` });
    } finally {
      setBusy(false);
    }
  }

  async function assignFootprintToComponents(componentIds: string[], footprintRef: string) {
    const ids = Array.from(new Set(componentIds.map((id) => id.trim()).filter(Boolean)));
    if (ids.length === 0) {
      setStatus({ ja: '対象コンポーネントが不明です', en: 'No target component was found.' });
      return;
    }

    const normalizedFootprint = footprintRef.trim();
    if (!normalizedFootprint) {
      setStatus({ ja: 'footprint_ref を入力してください', en: 'Enter a footprint_ref.' });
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
        ? { ja: `Footprint割当中: ${ids[0]} → ${normalizedFootprint}`, en: `Assigning footprint: ${ids[0]} → ${normalizedFootprint}` }
        : { ja: `Footprint一括割当中: ${ids.length}件 → ${normalizedFootprint}`, en: `Assigning footprints: ${ids.length} → ${normalizedFootprint}` },
    );


    try {
      await changeSets.send(assignChangeSet);
      setStatus(
        ids.length === 1
          ? { ja: `Footprint割当完了: ${ids[0]} → ${normalizedFootprint}`, en: `Footprint assigned: ${ids[0]} → ${normalizedFootprint}` }
          : { ja: `Footprint一括割当完了: ${ids.length}件 → ${normalizedFootprint}`, en: `Footprints assigned: ${ids.length} → ${normalizedFootprint}` },
      );
    } catch (error) {
      setStatus({ ja: `エラー: ${describeFailure('ja', error)}`, en: `Error: ${describeFailure('en', error)}` });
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
    setStatus({ ja: `プロパティ更新中: ${componentId}`, en: `Updating properties: ${componentId}` });
    try {
      await changeSets.send(draft);
      setStatus({ ja: `プロパティを更新しました: ${componentId}`, en: `Properties updated: ${componentId}` });
      return true;
    } catch (error) {
      setStatus({ ja: `エラー: ${describeFailure('ja', error)}`, en: `Error: ${describeFailure('en', error)}` });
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
    setStatus({ ja: `Value 整理中: ${fixes.length}件`, en: `Cleaning up values: ${fixes.length}` });
    try {
      await changeSets.send(draft);
      setStatus({ ja: `Value を整理しました: ${fixes.length}件`, en: `Values updated: ${fixes.length}` });
      return true;
    } catch (error) {
      setStatus({ ja: `エラー: ${describeFailure('ja', error)}`, en: `Error: ${describeFailure('en', error)}` });
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function assignSymbolToComponent(componentId: string, symbolRef: string) {
    const trimmedId = componentId.trim();
    if (!trimmedId) {
      setStatus({ ja: '対象コンポーネントが不明です', en: 'No target component was found.' });
      return;
    }

    const normalizedSymbol = symbolRef.trim();
    if (!normalizedSymbol) {
      setStatus({ ja: 'symbol_ref を入力してください', en: 'Enter a symbol_ref.' });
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
    setStatus({ ja: `Symbol割当中: ${trimmedId} → ${normalizedSymbol}`, en: `Assigning symbol: ${trimmedId} → ${normalizedSymbol}` });


    try {
      await changeSets.send(assignChangeSet);
      setStatus({ ja: `Symbol割当完了: ${trimmedId} → ${normalizedSymbol}`, en: `Symbol assigned: ${trimmedId} → ${normalizedSymbol}` });
    } catch (error) {
      setStatus({ ja: `エラー: ${describeFailure('ja', error)}`, en: `Error: ${describeFailure('en', error)}` });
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
