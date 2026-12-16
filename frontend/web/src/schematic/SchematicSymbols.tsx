import { useText } from '../common/language';
import { componentTypeLabel, normalizeRotation, renderUnresolvedSymbol } from './schematicHelpers';
import { isPowerGraphic, renderMultiPinSymbol, renderPowerSymbol } from './symbolGraphics';
import type { useCanvasInteraction } from './useCanvasInteraction';
import type { useSchematicFocus } from './useSchematicFocus';
import type { useSheetSelection } from './useSheetSelection';
import type { useSymbolGeometry } from './useSymbolGeometry';
import type { SchematicSelectionFilter, SchematicWorkspaceProps } from './workspaceTypes';

type Interaction = ReturnType<typeof useCanvasInteraction>;
type Props = Pick<SchematicWorkspaceProps,
  | 'componentPositions' | 'componentRotations'
  | 'selectedComponentIds' | 'selectedComponentId' | 'selectedPins'
  | 'onDeleteComponent' | 'onSelectNetLine' | 'onSelectComponents' | 'onSelectComponent'
> & {
  componentRenderEntries: ReturnType<typeof useSymbolGeometry>['entries'];
  toolMode: Interaction['toolMode'];
  dragState: Interaction['dragState'];
  selectionFilter: Pick<SchematicSelectionFilter, 'components'>;
  sheetSelection: Pick<ReturnType<typeof useSheetSelection>, 'clear'>;
  onStartDrag: Interaction['onStartDrag'];
  wireStartPin: Interaction['wireStartPin'];
  noConnectPins: ReadonlySet<string>;
  connectedPins: ReadonlySet<string>;
  annotationConnectedPins: ReadonlySet<string>;
  crossProbeKey: ReturnType<typeof useSchematicFocus>;
};

// Unresolved symbols remain generic and pinless; the refdes is never used to
// invent a library symbol or its pins.
export function SchematicSymbols(props: Props) {
  const t = useText();
  const {
    componentRenderEntries, toolMode, dragState, selectionFilter, sheetSelection,
    onStartDrag, wireStartPin, noConnectPins, connectedPins, annotationConnectedPins,
    crossProbeKey,
  } = props;
  return <>
    {componentRenderEntries.map((entry) => {
      const point = props.componentPositions[entry.instanceKey] ?? props.componentPositions[entry.component.id] ?? { x: 50, y: 50 };
      const rotation = normalizeRotation(
        props.componentRotations[entry.instanceKey] ?? props.componentRotations[entry.component.id] ?? 0,
      );
      const selected =
        props.selectedComponentIds.includes(entry.instanceKey)
        || props.selectedComponentId === entry.instanceKey
        || props.selectedComponentId === entry.component.id;
      // A part taller than it is wide — how the library draws most
      // 2-pin passives — has its pins running out of the top and
      // bottom, and the wires and net labels that leave along them.
      // Its text goes beside the body, KiCad-style; anything wider
      // than it is tall keeps its text above and below.
      // ICs and connectors have pins along their sides. Keep their identity
      // above that pin bank rather than using the middle-of-body passive label.
      // Labels always stay upright on screen regardless of component rotation.
      const multiPin = entry.layout.pins.length > 2;
      const quarterTurn = rotation === 90 || rotation === 270;
      const effW = quarterTurn ? entry.layout.height : entry.layout.width;
      const effH = quarterTurn ? entry.layout.width : entry.layout.height;
      const minY = entry.layout.cy - effH / 2;
      const maxX = entry.layout.cx + effW / 2;
      const maxY = entry.layout.cy + effH / 2;
      const upright = !multiPin && effH > effW;
      const textAnchor = upright ? 'start' : 'middle';
      const textX = upright ? maxX - 4 : entry.layout.cx;
      const refY = multiPin ? minY - 22 : upright ? entry.layout.cy - 14 : quarterTurn ? minY + 3 : minY + 12;
      const valueY = multiPin ? minY - 6 : upright ? entry.layout.cy + 1 : quarterTurn ? maxY + 6 : maxY - 6;
      const nameY = multiPin ? minY - 36 : upright ? entry.layout.cy + 36 : quarterTurn ? maxY + 20 : maxY + 12;
      const typeLabel = componentTypeLabel(entry.component);
      return (
        <g
          key={entry.instanceKey}
          data-component-id={entry.component.id}
          data-view-id={entry.instanceKey}
          transform={`translate(${point.x}, ${point.y}) rotate(${rotation} ${entry.layout.cx} ${entry.layout.cy})`}
          className={`comp-box ${selected ? 'comp-box-selected' : ''} ${toolMode === 'move' || toolMode === 'select' ? 'comp-box-move' : ''} ${dragState?.mode === 'move' && dragState.ids.includes(entry.instanceKey) ? 'comp-box-dragging' : ''}`}
          pointerEvents={selectionFilter.components ? 'auto' : 'none'}
          onClick={(event) => {
            event.stopPropagation();
            if (toolMode === 'delete') {
              props.onDeleteComponent(entry.instanceKey);
              return;
            }
            // Shift-click toggled the part on the press already.
            if (event.shiftKey) {
              return;
            }
            props.onSelectNetLine(null);
            // A part click is a new selection: labels a marquee
            // picked up before must not ride along into a Delete.
            sheetSelection.clear();
            props.onSelectComponents([entry.instanceKey]);
            props.onSelectComponent(entry.instanceKey);
          }}
          onMouseDown={(event) => onStartDrag(entry.instanceKey, event)}
        >
          <rect x={-10} y={-10} width={entry.layout.width + 20} height={entry.layout.height + 20} rx="8" fill="transparent" stroke="none" className="comp-hit" />
          {entry.graphic && isPowerGraphic(entry.graphic)
            ? renderPowerSymbol(entry.graphic, entry.layout)
            : entry.graphic
              ? renderMultiPinSymbol(entry.graphic, entry.layout, rotation)
              : renderUnresolvedSymbol(t('ui.symbol_unavailable'))}
          {entry.graphic && isPowerGraphic(entry.graphic) ? null : (
            <g transform={rotation ? `rotate(${-rotation} ${entry.layout.cx} ${entry.layout.cy})` : undefined}>
              <text x={textX} y={refY} textAnchor={textAnchor} className="comp-ref">
                {entry.component.refdes}{entry.unitName ? ` · ${entry.unitName}` : ""}
              </text>
              <text x={textX} y={valueY} textAnchor={textAnchor} className="comp-value">
                {entry.component.value}
              </text>
              {typeLabel ? (
                <text x={textX} y={nameY} textAnchor={textAnchor} className="comp-name">
                  {typeLabel}
                </text>
              ) : null}
            </g>
          )}
          {entry.layout.pins.map((pin) => {
            const pinId = `${entry.component.id}:${pin.number}`;
            const pinSelected = (toolMode === 'wire' && wireStartPin === pinId) || props.selectedPins.includes(pinId);
            // Hollow while nothing is on its net — the same mark a
            // label and a module terminal carry, so "not joined to
            // anything" reads the same wherever it appears. A power
            // port's glyph is its connection, so it is exempt.
            // A no-connect cross says the pin is open on purpose, so
            // it is drawn instead of the hollow "nothing here yet".
            const noConnect = noConnectPins.has(pinId);
            const pinOpen = !noConnect
              && !connectedPins.has(pinId)
              && !annotationConnectedPins.has(pinId)
              && !(entry.graphic && isPowerGraphic(entry.graphic));
            return (
              <g key={pinId} data-pin={pinId} aria-label={t('schematic.pin', pinId)}>
                <circle
                  cx={pin.x}
                  cy={pin.y}
                  r="7"
                  className="pin-node-hit"
                  pointerEvents="none"
                />
                <circle
                  cx={pin.x}
                  cy={pin.y}
                  r="4.8"
                  className={`pin-endpoint-marker ${pinSelected ? 'pin-endpoint-marker-selected' : ''}`}
                  pointerEvents="none"
                />
                {noConnect ? (
                  <path
                    d={`M ${pin.x - 5} ${pin.y - 5} L ${pin.x + 5} ${pin.y + 5} M ${pin.x + 5} ${pin.y - 5} L ${pin.x - 5} ${pin.y + 5}`}
                    className="pin-no-connect"
                    pointerEvents="none"
                  >
                    <title>{`${pinId} · ${t('schematic.noConnect')}`}</title>
                  </path>
                ) : (
                  <circle
                    cx={pin.x}
                    cy={pin.y}
                    r="3"
                    className={`pin-node ${pinOpen ? 'pin-node-open' : ''} ${pinSelected ? 'pin-node-selected' : ''}`}
                    pointerEvents="none"
                  >
                    <title>{pinOpen ? `${pinId} · ${t('schematic.unconnected')}` : pinId}</title>
                  </circle>
                )}
              </g>
            );
          })}
        </g>
      );
    })}

    {/* Cross-probe pulse: rings out from the part the PCB pointed at. */}
    {crossProbeKey ? (() => {
      const entry = componentRenderEntries.find((item) => item.instanceKey === crossProbeKey.instanceKey);
      const point = entry && (props.componentPositions[entry.instanceKey] ?? props.componentPositions[entry.component.id]);
      if (!entry || !point) return null;
      const rotation = normalizeRotation(
        props.componentRotations[entry.instanceKey] ?? props.componentRotations[entry.component.id] ?? 0,
      );
      return (
        <g
          key={crossProbeKey.nonce}
          transform={`translate(${point.x}, ${point.y}) rotate(${rotation} ${entry.layout.cx} ${entry.layout.cy})`}
          pointerEvents="none"
        >
          {[0, 1].map((ring) => (
            <rect
              key={ring}
              x={-8}
              y={-8}
              width={entry.layout.width + 16}
              height={entry.layout.height + 16}
              rx={6}
              className="schematic-crossprobe-ring"
              style={{ animationDelay: `${ring * 0.45}s` }}
            />
          ))}
        </g>
      );
    })() : null}


  </>;
}
