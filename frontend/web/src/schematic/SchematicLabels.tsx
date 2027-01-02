import {usePublicReview} from '../project/PublicReview';
import { useText } from '../common/language';
import type { MouseEvent } from 'react';
import { portCaption, type HierarchyCanvasModel } from './hierarchyCanvas';
import { modulePortMarkerPath, movableLabelHitBox, truncateLabel } from './schematicHelpers';
import { SheetNetLabel, type LabelDragTarget } from './SheetNetLabels';
import type { SchematicPoint } from './types';
import type { ToolMode } from './schematicInteractionHelpers';
import type { useHeldConnection } from './useHeldConnection';
import type { useSheetSelection } from './useSheetSelection';
import type { SchematicSelectionFilter, SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps, 'onSelectComponent' | 'onSelectComponents' | 'onSelectNetLine' | 'sheetLabels'> & {
  hierarchyCanvas: Pick<HierarchyCanvasModel, 'instances' | 'terminals' | 'labels' | 'netLabels'>;
  sheetSelection: Pick<ReturnType<typeof useSheetSelection>, 'isSelected' | 'select'>;
  heldConnection: Pick<ReturnType<typeof useHeldConnection>, 'heldPort' | 'heldPinLabel' | 'heldNetLabel'>;
  selectionFilter: Pick<SchematicSelectionFilter, 'labels'>;
  toolMode: ToolMode;
  annotationConnectedLabels: Set<string>;
  labelMirrors: Set<string>;
  netLabelIsConnected: (label: HierarchyCanvasModel['netLabels'][number]) => boolean;
  beginInstancePortDrag: ReturnType<typeof import('./useInstancePortPlacementDrag').useInstancePortPlacementDrag>['beginInstancePortDrag'];
  beginLabelDrag: (label: LabelDragTarget, event: MouseEvent<SVGTextElement | SVGGElement>) => void;
  beginPortConnection: (port: HierarchyCanvasModel['terminals'][number], event: MouseEvent<SVGGElement>) => void;
  beginNetLabelConnection: (label: HierarchyCanvasModel['netLabels'][number], event: MouseEvent<SVGGElement>) => void;
  removeNetLabel: (key: string) => void | Promise<void>;
  labelPositions: Record<string, SchematicPoint>;
};

/** Label paint order and hit targets, independent of persistence and circuit commands. */
export function SchematicLabels(props: Props) {
  const t = useText();
  const review=usePublicReview();
  const {
    hierarchyCanvas, sheetSelection, heldConnection, selectionFilter,
    toolMode, annotationConnectedLabels, labelMirrors, netLabelIsConnected,
    beginLabelDrag, beginPortConnection, beginNetLabelConnection, removeNetLabel,
    labelPositions,
  } = props;
  const anchors = new Map(hierarchyCanvas.instances.flatMap(instance =>
    instance.ports.map(port => [`${port.x},${port.y}`, { instance, port }] as const)
  ));
  return <>
    {hierarchyCanvas.terminals.map((port) => (
      <g
        key={port.id}
        className={`module-port-terminal module-port-terminal-${port.side} ${sheetSelection.isSelected(port.key) ? 'module-port-terminal-selected' : ''} ${heldConnection.heldPort?.portId === `module:${port.id}` ? 'module-port-terminal-pending' : ''}`}
        pointerEvents={selectionFilter.labels ? 'auto' : 'none'}
        onMouseDown={(event) => {
          if (toolMode === 'wire') {
            beginPortConnection(port, event);
            return;
          }
          beginLabelDrag({ key: port.key, x: port.x, y: port.y }, event);
        }}
        onClick={(event) => {
          event.stopPropagation();
          if (toolMode === 'wire') {
            return;
          }
          sheetSelection.select(port.key);
          props.onSelectComponent(null);
          props.onSelectComponents([]);
          props.onSelectNetLine(null);
        }}
      >
        {(() => {
          const textX = port.side === 'left' ? port.x + 14 : port.x - 14;
          const textY = port.y - 8;
          const hit = movableLabelHitBox(textX, textY, portCaption(port), port.side === 'left' ? 'start' : 'end');
          return <rect x={hit.x} y={hit.y} width={hit.width} height={hit.height} className="schematic-label-hit-target" />;
        })()}
        {/* The connection point, and a lead from it to the name.
                      The arrow alone reads as a decoration on the text: it
                      does not say that the point it is centred on is where
                      the port joins a pin, and an unconnected terminal looked
                      no different from a connected one. Hollow means nothing
                      is on it yet. */}
        <line
          className="module-port-lead"
          x1={port.x}
          y1={port.y}
          x2={port.side === 'left' ? port.x + 12 : port.x - 12}
          y2={port.y}
        />
        <path d={modulePortMarkerPath(port.x, port.y, port.side, port.direction)} className="module-port-direction" />
        <circle
          cx={port.x}
          cy={port.y}
          r={3.2}
          className={`module-port-anchor ${port.connected || annotationConnectedLabels.has(`module-port:${port.id}`) ? '' : 'module-port-anchor-open'}`}
        />
        <text x={port.side === 'left' ? port.x + 14 : port.x - 14} y={port.y - 8} textAnchor={port.side === 'left' ? 'start' : 'end'}>
          {truncateLabel(portCaption(port), 18)}
        </text>
        {port.net_name && port.net_name !== port.name ? (
          <text
            x={port.side === 'left' ? port.x + 14 : port.x - 14}
            y={port.y + 12}
            textAnchor={port.side === 'left' ? 'start' : 'end'}
            className="module-port-terminal-net"
          >
            {truncateLabel(port.net_name, 18)}
          </text>
        ) : null}
        <title>
          {t(port.required ? 'schematic.portRequired' : 'schematic.port',
            t(`library.pinType.${port.direction}`), t(`schematic.signal.${port.signal_type}`), port.width)}
          {' · '}{port.net_name ? t('schematic.net', port.net_name) : t('schematic.unconnected')}
        </title>
      </g>
    ))}

    {hierarchyCanvas.labels.map((label) => (
      <g
        key={label.key}
        data-net={review?label.name:undefined}
        data-review-selected={review?.net===label.name||undefined}
        onClickCapture={review?e=>{e.stopPropagation();review.selectNet(label.name);}:undefined}
        className={`schematic-module-label-group ${(review ? review.net === label.name : sheetSelection.isSelected(label.key)) ? 'schematic-module-label-group-selected' : ''} ${heldConnection.heldPinLabel?.key === label.key ? 'schematic-module-label-group-pending' : ''}`}
        pointerEvents={selectionFilter.labels ? 'auto' : 'none'}
        onMouseDown={(event) => beginLabelDrag(label, event)}
        onClick={(event) => {
          if (!selectionFilter.labels) return;
          event.stopPropagation();
          sheetSelection.select(label.key);
          props.onSelectComponent(null);
          props.onSelectComponents([]);
          props.onSelectNetLine(null);
        }}
      >
        {(() => {
          const hit = movableLabelHitBox(label.x, label.y, label.name, label.anchor);
          return (
            <rect
              x={hit.x}
              y={hit.y}
              width={hit.width}
              height={hit.height}
              className="schematic-label-hit-target"
            />
          );
        })()}
        {!label.connected ? (
          <rect
            x={(label.anchor === 'start' ? label.x : label.x) - 2}
            y={label.y + 1}
            width={4}
            height={4}
            className="schematic-label-anchor"
          />
        ) : null}
        <text
          x={label.x}
          y={label.y}
          textAnchor={label.anchor}
          className="schematic-module-net-label"
        >
          {label.name}
        </text>
      </g>
    ))}

    {/* Free-standing net labels: a name on the sheet that things are
                  wired to, rather than one written at a pin. Drawn like a
                  module terminal because that is what it behaves like — a
                  connection point carrying a name — with a hollow anchor while
                  nothing is on its net. */}
    {hierarchyCanvas.netLabels.map((label) => {
      const connected = netLabelIsConnected(label);
      const mirrored = labelMirrors.has(label.key);
      const attached = anchors.get(`${label.x},${label.y}`);
      const bottom = attached?.port.side === 'bottom';
      return <g
        key={label.key}
        data-net={review?label.net:undefined}
        data-review-selected={review?.net===label.net||undefined}
        onClickCapture={review?e=>{e.stopPropagation();review.selectNet(label.net);}:undefined}
        className={`schematic-net-label-free ${(review ? review.net === label.net : sheetSelection.isSelected(label.key)) ? 'schematic-net-label-free-selected' : ''} ${heldConnection.heldNetLabel?.key === label.key ? 'schematic-net-label-free-pending' : ''}`}
        pointerEvents={selectionFilter.labels ? 'auto' : 'none'}
        aria-label={t('schematic.label', label.net)}
        onMouseDown={(event) => {
          if (toolMode === 'wire') {
            beginNetLabelConnection(label, event);
            return;
          }
          if (toolMode === 'delete') {
            return;
          }
          // The label paints over the port dot. Drag them together unless the
          // operator explicitly holds Alt to detach the label.
          if (attached && !event.altKey) {
            props.beginInstancePortDrag(attached.instance, attached.port, event);
            return;
          }
          beginLabelDrag({ key: label.key, x: label.x, y: label.y }, event);
        }}
        onClick={(event) => {
          event.stopPropagation();
          if (toolMode === 'wire') {
            return;
          }
          if (toolMode === 'delete') {
            void removeNetLabel(label.key);
            return;
          }
          sheetSelection.select(label.key);
          props.onSelectComponent(null);
          props.onSelectComponents([]);
          props.onSelectNetLine(null);
        }}
      >
        {(() => {
          const hit = mirrored
            ? movableLabelHitBox(label.x - 10, label.y - 4, label.net, 'end')
            : movableLabelHitBox(label.x + 10, label.y - 4, label.net, 'start');
          return <rect x={hit.x} y={hit.y} width={hit.width} height={hit.height} className="schematic-label-hit-target" />;
        })()}
        <line className="net-label-free-lead" x1={label.x} y1={label.y} x2={label.x + (mirrored ? -8 : 8)} y2={label.y} />
        <circle
          cx={label.x}
          cy={label.y}
          r={3.2}
          className={`net-label-free-anchor ${connected || annotationConnectedLabels.has(label.key) ? '' : 'net-label-free-anchor-open'}`}
        />
        <text
          x={label.x + (mirrored ? -10 : 10)}
          y={label.y + (bottom ? 14 : -4)}
          textAnchor={mirrored ? 'end' : 'start'}
          className="net-label-free-text"
        >
          {truncateLabel(label.net, 20)}
        </text>
        <title>
          {connected
            ? t('schematic.net', label.net)
            : annotationConnectedLabels.has(label.key)
              ? `${label.net} · ${t('schematic.wiredPending')}`
              : `${label.net} · ${t('schematic.unconnected')}`}
        </title>
      </g>;
    })}

    {/*
                Net labels are drawn after the symbols, so a label that sits
                over one stays readable and, more to the point, stays grabbable:
                SVG hit-testing follows paint order, and every symbol carries a
                transparent hit area a little larger than its body. Drawn before
                the symbols, any label overlapping one could not be picked up at
                all.
              */}
    {props.sheetLabels.map((label) => (
      <SheetNetLabel
        key={label.key}
        label={label}
        position={labelPositions[label.key] ?? { x: label.x, y: label.y }}
        selected={sheetSelection.isSelected(label.key)}
        labelsSelectable={selectionFilter.labels}
        onBeginLabelDrag={beginLabelDrag}
        onSelectLabel={sheetSelection.select}
      />
    ))}

  </>;
}
