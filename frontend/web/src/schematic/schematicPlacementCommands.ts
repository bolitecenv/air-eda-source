import { describeFailure } from '../common/messages';
import type { SchematicPoint } from './types';
import { isPowerGraphic, parseSymbolRef, powerNetName } from './symbolGraphics';
import { componentIdFromSymbolRef } from './useSchematicLibrary';
import type { useSchematicLibrary } from './useSchematicLibrary';
import type { useSchematicLayout } from './useSchematicLayout';
import { defaultComponentValue, nextComponentIndex, refdesPrefixFromSymbol } from './componentValues';
import type { SchematicComponentCommandContext } from './componentCommandTypes';

type Params = SchematicComponentCommandContext
  & Pick<ReturnType<typeof useSchematicLibrary>, 'symbolLibraryItems' | 'symbolGraphics' | 'loadSymbolGraphics'>
  & Pick<ReturnType<typeof useSchematicLayout>, 'seedComponentPlacement' | 'seedInstancePlacement' | 'flushLayoutWrite' | 'nudgeComponent' | 'rotateComponent'>
  & {
    selectedComponentId: string | null;
    selectedComponentIds?: string[];
    pushHistory: () => void;
    setShowAddPartsOverlay: (open: boolean) => void;
  };

/** Coordinates placement seeding, circuit creation, and the final layout flush. */
export function createSchematicPlacementCommands({
  project, componentCount, moduleParentId, changeSets, setBusy, setStatus, selectedComponentId,
  selectedComponentIds = [],
  symbolLibraryItems, symbolGraphics, loadSymbolGraphics, seedComponentPlacement, seedInstancePlacement,
  flushLayoutWrite, nudgeComponent, rotateComponent, pushHistory, setShowAddPartsOverlay,
}: Params) {
  function beginComponentDrag() {
    pushHistory();
  }

  /// The gesture is over, so there is nothing left to coalesce: post the layout
  /// now rather than making the operator wait out a debounce that exists only to
  /// throttle a drag that has already ended. The backend routes the wires from
  /// the placements, so this is what the redrawn sheet is waiting on.
  function endComponentDrag() {
    flushLayoutWrite();
  }

  function nudgeSelected(dx: number, dy: number) {
    const targets = selectedComponentIds.length > 0
      ? selectedComponentIds
      : selectedComponentId ? [selectedComponentId] : [];
    if (targets.length === 0) {
      setStatus({ ja: '先に回路図上の部品を選択してください', en: 'Select a component on the schematic first.' });
      return;
    }

    pushHistory();
    for (const target of targets) {
      nudgeComponent(target, dx, dy);
    }
  }

  function rotateSelectedComponent(step = 90) {
    const targets = selectedComponentIds.length > 0
      ? selectedComponentIds
      : selectedComponentId ? [selectedComponentId] : [];
    if (targets.length === 0) {
      setStatus({ ja: '先に回路図上の部品を選択してください', en: 'Select a component on the schematic first.' });
      return;
    }

    pushHistory();
    for (const target of targets) {
      rotateComponent(target, step);
    }
    setStatus(targets.length > 1 ? { ja: `${targets.length}個の部品を回転しました`, en: `Components rotated: ${targets.length}` } : { ja: '部品を回転しました', en: 'Component rotated.' });
  }

  async function placeSymbolItemToSchematic(symbolRef: string) {
    const normalizedSymbol = symbolRef.trim().toUpperCase();
    if (!normalizedSymbol) {
      setStatus({ ja: 'symbol_ref が空です', en: 'symbol_ref is empty.' });
      return;
    }

    const mapped = symbolLibraryItems.find((item) => item.symbol_ref === normalizedSymbol);
    const footprintRef = mapped?.mapped_footprint_ref ?? 'UNKNOWN_FOOTPRINT';

    const nextIndex = nextComponentIndex(project, componentCount);
    const refPrefix = refdesPrefixFromSymbol(normalizedSymbol);
    const refdes = `${refPrefix}${nextIndex}`;
    const componentId = `cmp-${nextIndex}`;

    setBusy(true);
    setStatus({ ja: `Symbol配置中: ${normalizedSymbol}`, en: `Placing symbol: ${normalizedSymbol}` });

    const directPlacement = changeSets.draft(`place symbol ${normalizedSymbol}`, [
      {
        op: 'add_component',
        component: {
          id: componentId,
          refdes,
          value: normalizedSymbol,
          footprint_ref: footprintRef,
          symbol_ref: normalizedSymbol,
        },
      },
    ]);

    try {
      const data = await changeSets.send(directPlacement);
      setShowAddPartsOverlay(false);
      setStatus(
        footprintRef === 'UNKNOWN_FOOTPRINT'
          ? { ja: `配置完了: ${refdes}（footprint未割当。LibraryページでSymbol↔Footprintを編集してください）`, en: `Placed ${refdes}. Assign a footprint to the symbol in the library.` }
          : { ja: `配置完了: ${refdes} (${data.applied_changeset_id})`, en: `Placed ${refdes} (${data.applied_changeset_id})` },
      );
    } catch (error) {
      setStatus({ ja: `エラー: ${describeFailure('ja', error)}`, en: `Error: ${describeFailure('en', error)}` });
    } finally {
      setBusy(false);
    }
  }

  /// Add a library symbol to the sheet.
  ///
  /// `at` is where the operator dropped it. Without one the part is left for
  /// the backend's auto-layout, which is what happens when it is added from
  /// somewhere that has no cursor to speak of.
  async function placeSymbolGraphicToSchematic(symbolKey: string, at?: SchematicPoint) {
    const key = symbolKey.trim();
    if (!key) {
      setStatus({ ja: 'symbol が空です', en: 'Symbol is empty.' });
      return;
    }

    const { base, unit } = parseSymbolRef(key);
    // The symbol may be from a search whose component isn't loaded yet;
    // pull its geometry on demand so reference/footprint resolve correctly.
    let graphic = symbolGraphics[base] ?? symbolGraphics[key];
    if (!graphic) {
      const id = componentIdFromSymbolRef(base);
      if (id) {
        const fetched = await loadSymbolGraphics([id]);
        graphic = fetched[id] ?? symbolGraphics[id];
      }
    }
    if (!graphic) {
      setStatus({ ja: `部品情報を読み込めませんでした: ${key}。部品を選び直してください。`, en: `Could not load part ${key}. Select the part again.` });
      return;
    }
    const referencePrefix = (graphic.reference || 'U').replace(/[0-9]+$/, '').trim() || 'U';
    const footprintRef = graphic?.footprint || 'UNKNOWN_FOOTPRINT';
    const shortName = base.includes(':') ? base.split(':').pop() ?? base : base;

    const nextIndex = nextComponentIndex(project, componentCount);
    const refdes = `${referencePrefix}${nextIndex}`;
    const componentId = `cmp-${nextIndex}`;
    const baseValue = defaultComponentValue(graphic, referencePrefix, shortName);
    const value = unit != null ? `${baseValue} (U${unit})` : baseValue;

    setBusy(true);
    setStatus({ ja: `Symbol配置中: ${key}`, en: `Placing symbol: ${key}` });

    if (at) {
      // Recorded before the part exists, and deliberately so. The response to
      // the changeset re-runs the layout effect, and a project whose layout has
      // no placement for a component sends the whole sheet off to auto-layout —
      // which would take the part straight back out of the operator's hands.
      // A local placement plus the dirty flag makes that pass merge instead,
      // and `flushLayoutWrite` then sends it on to the backend.
      seedComponentPlacement(componentId, at);
    }

    // Power ports behave like KiCad net labels: placing one ties its single pin
    // to the global net named after the symbol, so every port with the same name
    // (and anything wired to it) lands on one net.
    const powerNet = graphic && isPowerGraphic(graphic) ? powerNetName(graphic) : null;

    const directPlacement = changeSets.draft(`place kicad symbol ${key}`, [
      {
        op: 'add_component',
        component: {
          id: componentId,
          refdes,
          value,
          footprint_ref: footprintRef,
          symbol_ref: key,
        },
      },
      ...(powerNet
        ? [
          {
            op: 'connect_net' as const,
            net_name: powerNet,
            pin: `${componentId}:1`,
          },
        ]
        : []),
    ]);

    try {
      await changeSets.send(directPlacement);
      setShowAddPartsOverlay(false);
      // The drop is a finished gesture, so the placement goes now rather than
      // waiting out a debounce that only exists to throttle a drag.
      if (at) {
        flushLayoutWrite();
      }
      setStatus(
        footprintRef === 'UNKNOWN_FOOTPRINT'
          ? { ja: `配置完了: ${refdes} ← ${key}（footprint未割当）`, en: `Placed ${refdes} ← ${key} (no footprint assigned)` }
          : { ja: `配置完了: ${refdes} ← ${key} (${footprintRef})`, en: `Placed ${refdes} ← ${key} (${footprintRef})` },
      );
    } catch (error) {
      setStatus({ ja: `エラー: ${describeFailure('ja', error)}`, en: `Error: ${describeFailure('en', error)}` });
    } finally {
      setBusy(false);
    }
  }

  /// Create a module and place an instance of it on the current sheet in one
  /// changeset, at the point the operator dropped it — the module-instance
  /// analogue of `placeSymbolGraphicToSchematic`. Returns whether it landed,
  /// so the caller can decide whether to refresh anything that lists modules.
  async function createModuleAndPlaceInstance(
    draft: { moduleId: string; moduleName: string; description: string | null; instanceId: string; refdes: string },
    at: SchematicPoint & { width?: number; height?: number },
  ): Promise<boolean> {
    const moduleId = draft.moduleId.trim();
    const moduleName = draft.moduleName.trim();
    const instanceId = draft.instanceId.trim();
    const refdes = draft.refdes.trim();
    if (!moduleId || !moduleName || !instanceId || !refdes) {
      setStatus({ ja: 'モジュール情報が不足しています', en: 'Module details are missing.' });
      return false;
    }
    if (!moduleParentId) {
      setStatus({ ja: '配置先のモジュールが不明です', en: 'The destination module is unknown.' });
      return false;
    }

    const width = Math.max(180, Math.round(at.width ?? 180));
    const height = Math.max(80, Math.round(at.height ?? 80));

    setBusy(true);
    setStatus({ ja: `モジュール作成中: ${moduleId}`, en: `Creating module: ${moduleId}` });

    // Recorded before the instance exists on the backend, mirroring
    // placeSymbolGraphicToSchematic: the response re-runs the layout
    // hydration effect, and an instance with no layout entry yet would be
    // indistinguishable from one the operator hasn't placed.
    seedInstancePlacement(instanceId, { x: at.x, y: at.y, width, height });

    try {
      const data = await changeSets.apply(`create module ${moduleId}`, [
        {
          op: 'create_module',
          module: {
            id: moduleId,
            name: moduleName,
            interface_version: 1,
            description: draft.description || null,
            ports: [],
            components: [],
            instances: [],
            nets: [],
            layout: {},
          },
        },
        {
          op: 'instantiate_module',
          parent_module_id: moduleParentId,
          instance: { id: instanceId, refdes, module_id: moduleId, expected_interface_version: 1, parameters: {} },
        },
      ]);
      // The drop is a finished gesture, so the placement goes now rather than
      // waiting out a debounce that only exists to throttle a drag.
      flushLayoutWrite();
      setStatus({ ja: `モジュール作成完了: ${moduleId} (${data.applied_changeset_id})`, en: `Module created: ${moduleId} (${data.applied_changeset_id})` });
      return true;
    } catch (error) {
      setStatus({ ja: `エラー: ${describeFailure('ja', error)}`, en: `Error: ${describeFailure('en', error)}` });
      return false;
    } finally {
      setBusy(false);
    }
  }

  return {
    beginComponentDrag, endComponentDrag, nudgeSelected, rotateSelectedComponent,
    placeSymbolItemToSchematic, placeSymbolGraphicToSchematic, createModuleAndPlaceInstance,
  };
}
