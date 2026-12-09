import type { MouseEvent } from 'react';
import { instancePortPlacementKey } from './hierarchyCanvas';
import type { SchematicNetLine, SchematicPoint } from './types';
import type { useCanvasInteraction } from './useCanvasInteraction';
import type { useHeldConnection } from './useHeldConnection';
import type { useSheetSelection } from './useSheetSelection';
import type { useSheetLabelPlacements } from './useSheetLabelPlacements';
import type { useSchematicPlacementTools } from './useSchematicPlacementTools';
import type { SchematicSelectionFilter, SchematicWorkspaceProps } from './workspaceTypes';

type Params = Pick<ReturnType<typeof useCanvasInteraction>,
  'toolMode' | 'wireStartPin' | 'wireStartPoint' | 'onPinMouseClick' | 'resetWireInteraction'
  | 'resolveWireTarget' | 'closeWireAt' | 'beginWireAt' | 'selectNetLine'>
  & Pick<ReturnType<typeof useSchematicPlacementTools>, 'setLabelTarget' | 'setLabelDraft' | 'commitHierLabelPlacement'>
  & {
    props: Pick<SchematicWorkspaceProps, 'canEditLayout' | 'canEditCircuit' | 'netNameOfPin' | 'onReconnectLabel'
      | 'onBeginLayoutChange' | 'onSelectComponent' | 'onSelectComponents' | 'onSelectNetLine' | 'onEditSchematicWire'>;
    heldConnection: Pick<ReturnType<typeof useHeldConnection>, 'heldPort' | 'abandon' | 'takePinLabel' | 'pressPort' | 'pressNetLabel'>;
    sheetSelection: Pick<ReturnType<typeof useSheetSelection>, 'select' | 'clear'>;
    selectionFilter: Pick<SchematicSelectionFilter, 'labels'>;
    clearLabelPlacement: ReturnType<typeof useSheetLabelPlacements>['clearLabelPlacement'];
    beginLabelPlacementDrag: ReturnType<typeof useSheetLabelPlacements>['beginLabelDrag'];
    rawCanvasPoint: (event: MouseEvent<SVGElement>) => SchematicPoint | null;
    canvasPoint: (event: MouseEvent<SVGElement>) => SchematicPoint | null;
    canStartGroupDrag?: (labelKey: string) => boolean;
    onStartGroupDrag?: (event: MouseEvent<SVGElement>) => void;
  };

/** Routes a sheet press to the active tool while coordinating wire and label selection. */
export function createSchematicConnectionInteractions({
  props, toolMode, wireStartPin, wireStartPoint, heldConnection, sheetSelection, selectionFilter,
  onPinMouseClick, resetWireInteraction, clearLabelPlacement, rawCanvasPoint, canvasPoint,
  beginLabelPlacementDrag, resolveWireTarget, closeWireAt, beginWireAt, selectNetLine, setLabelTarget,
  setLabelDraft, commitHierLabelPlacement, canStartGroupDrag, onStartGroupDrag,
}: Params) {
  function beginLabelDrag(
    label: { key: string; x: number; y: number; name?: string; pin?: string; connected?: boolean },
    event: MouseEvent<SVGTextElement | SVGGElement>,
  ) {
    if (event.button !== 0) return;
    if (toolMode === 'wire' && label.pin) {
      // A held terminal is looking for a pin, and a label is the readable way
      // to point at one: clicking the name means the pin under it.
      if (heldConnection.heldPort) {
        onPinMouseClick(label.pin, label.pin.split(':')[0], event);
        return;
      }
      if (!label.connected) {
        event.preventDefault();
        event.stopPropagation();
        sheetSelection.select(label.key);
        const netName = label.name ?? props.netNameOfPin(label.pin) ?? '';
        if (!netName) return;
        if (wireStartPin && wireStartPin !== label.pin) {
          void props.onReconnectLabel(label.pin, wireStartPin, netName).then((success) => {
            if (!success) return;
            void clearLabelPlacement(label.key);
            heldConnection.abandon();
            resetWireInteraction();
          });
          return;
        }
        heldConnection.takePinLabel({ key: label.key, pin: label.pin, netName });
        return;
      }
      onPinMouseClick(label.pin, label.pin.split(':')[0], event);
      return;
    }
    if (!props.canEditLayout || !selectionFilter.labels || (toolMode !== 'select' && toolMode !== 'move')) return;
    if (!event.shiftKey && canStartGroupDrag?.(label.key) && onStartGroupDrag) {
      onStartGroupDrag(event);
      return;
    }
    const point = rawCanvasPoint(event);
    if (!point) return;
    event.preventDefault();
    event.stopPropagation();
    props.onBeginLayoutChange();
    sheetSelection.select(label.key);
    props.onSelectComponent(null);
    props.onSelectComponents([]);
    props.onSelectNetLine(null);
    beginLabelPlacementDrag(label.key, { x: label.x, y: label.y }, point);
  }

  /// Take a module port terminal as one end of a connection, or close one that
  /// is already in progress from a pin. Placing a hierarchical label wires it
  /// to whatever it was dropped on; this is how it is joined to something
  /// afterwards — to a bare pin, or to a pin that an existing label has already
  /// named, in which case the port joins that net and the label goes on naming
  /// it.
  function beginPortConnection(
    port: { id: string; key: string; name: string; x: number; y: number },
    event: MouseEvent<SVGGElement>,
  ) {
    if (event.button !== 0 || !props.canEditCircuit) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    sheetSelection.select(port.key);
    heldConnection.pressPort({
      portId: `module:${port.id}`,
      terminalId: port.id,
      name: port.name,
      x: port.x,
      y: port.y,
    });
  }

  /// Child-instance ports are electrical endpoints too. They already live on
  /// their resolved block edge, so no terminal-placement write precedes the
  /// same authored polyline used for every other wire.
  function beginInstancePortConnection(
    instance: { id: string },
    port: { id: string; name: string; x: number; y: number },
    event: MouseEvent<SVGGElement>,
  ) {
    if (event.button !== 0 || !props.canEditCircuit) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    sheetSelection.select(instancePortPlacementKey(instance.id, port.id));
    heldConnection.pressPort({
      portId: `instance:${instance.id}:${port.id}`,
      name: port.name,
      x: port.x,
      y: port.y,
    });
  }

  /// Pick up a free-standing net label with the wire tool, or close a run that
  /// started somewhere else onto it. What the connection means depends on the
  /// other end: a pin joins the net the label names, and a hierarchy endpoint
  /// becomes another endpoint of it. Either way the label keeps naming the net
  /// — that is what a label is for.
  function beginNetLabelConnection(
    label: { key: string; net: string; x: number; y: number },
    event: MouseEvent<SVGGElement>,
  ) {
    if (event.button !== 0 || !props.canEditCircuit) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    sheetSelection.select(label.key);
    heldConnection.pressNetLabel(label);
  }

  function selectWireFromRouteLabel(key: string) {
    // A wire name selects the wire, never the name itself. Dragging the name
    // still moves it, but Delete then has one unambiguous object to act on.
    sheetSelection.clear();
    props.onSelectNetLine(key);
    props.onSelectComponent(null);
    props.onSelectComponents([]);
  }

  function handleWireClick(line: SchematicNetLine, event: MouseEvent<SVGPathElement>) {
    if (toolMode === 'wire') {
      event.preventDefault();
      event.stopPropagation();
      const point = rawCanvasPoint(event);
      if (!point) return;
      void resolveWireTarget(point).then((target) => {
        if (!target || target.kind !== 'wire') return;
        const resolved = { x: target.x, y: target.y };
        if (wireStartPoint) {
          if (closeWireAt(resolved)) heldConnection.abandon();
        } else {
          beginWireAt(resolved);
        }
      });
      return;
    }
    if (toolMode === 'label') {
      event.stopPropagation();
      // `fromPin` is part of the server sheet DTO. Do not derive an endpoint
      // from the client project's flat net projection; the command will
      // re-resolve this pointer against its current saved sheet.
      setLabelTarget({ pin: line.fromPin || null, at: rawCanvasPoint(event) });
      setLabelDraft(line.name);
      return;
    }
    if (toolMode === 'hierlabel') {
      event.stopPropagation();
      void commitHierLabelPlacement(line.fromPin || null, rawCanvasPoint(event));
      return;
    }
    selectNetLine(line.key, event);
  }

  /// Double-clicking an authored run is how a long connection gains another
  /// pair of bends.  It never asks the router to redraw the rest of the wire:
  /// only a short orthogonal jog is spliced into the stored polyline.
  function addAuthoredWireDetour(
    line: SchematicNetLine,
    event: MouseEvent<SVGPathElement>,
  ) {
    if (!line.authored || !props.canEditCircuit || (toolMode !== 'select' && toolMode !== 'move')) {
      return;
    }
    const point = canvasPoint(event);
    if (!point) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    props.onBeginLayoutChange();
    props.onSelectNetLine(line.key);
    props.onSelectComponent(null);
    props.onSelectComponents([]);
    void props.onEditSchematicWire(line.key, { kind: 'insert_detour', x: point.x, y: point.y });
  }

  /// The middle runs which a detour creates can be removed independently.  A
  /// context click is intentionally kept off the ordinary wire stroke, where
  /// browsers reserve it for the canvas menu; the selected run handle makes
  /// the destructive target explicit.
  function removeAuthoredWireSegment(
    line: SchematicNetLine,
    segmentIndex: number,
    event: MouseEvent<SVGLineElement>,
  ) {
    if (!line.authored || !props.canEditCircuit) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    props.onBeginLayoutChange();
    void props.onEditSchematicWire(line.key, { kind: 'remove_segment', segment_index: segmentIndex });
  }

  return {
    beginLabelDrag, beginPortConnection, beginInstancePortConnection, beginNetLabelConnection,
    handleWireClick, addAuthoredWireDetour, removeAuthoredWireSegment, selectWireFromRouteLabel,
  };
}
