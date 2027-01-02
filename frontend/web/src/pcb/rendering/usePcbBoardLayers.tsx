import { useLanguage } from '../../common/language';
import { useLabel } from '../../common/labels';
import { preparePads, pourInstances, requiresSvgPour } from './surfaceInstances';
import { traceInstances, viaInstances, layerOpacity, LAYER_DIM } from './copperInstances';
import { intersectsTrace, intersectsCutout, pourCoverage, type PaintWindow } from './paintWindow';
import { readableViaLabels, topViaTargets } from './viaLabels';
import { traceCommand } from '../traceArc';
import { cloneElement, memo, useMemo } from 'react';
import { tracePaths } from './tracePaths';
import { isFootprintUnassigned,isNonPlatedHole,transformedFootprintAabb,transformFootprintPoint } from '../footprints';
import { footprintPadArtwork } from './footprintPadArtwork';
import { isBackSidePart,layerColor,padTextLayout,resolvePadShape,shortNetName,trackNameLabels,type RenderPad } from '../pcbHelpers';
import { isEditableText,textLayerId } from './pcbText';
import { livePourEntries,pourEntryTitle } from '../pourEntries';
import type { PcbControllerParams,PcbLayerId } from '../types';
import { copperRegionPath,layerLabel,layerLongLabel } from '../types';
import { viaDisplayKind,viaHalfPaths,viaKindColor,viaKindLabel,viaLayerSpan,viaReachesLayer } from '../viaDisplay';
import type { PartTextVisibility } from '../usePartTextVisibility';
import type { usePcbController } from '../usePcbController';

type BoardView = Pick<ReturnType<typeof usePcbController>,
  | 'activeLayer'
  | 'autoRouteActiveNets'
  | 'autoRoutePartial'
  | 'autoRouteRunning'
  | 'copperGraphicsLive'
  | 'drawings'
  | 'geometryErrors'
  | 'getPartFootprintGeometry'
  | 'isPartShown'
  | 'layers'
  | 'padNets'
  | 'partSides'
  | 'parts'
  | 'pourEntries'
  | 'pourEntryMarkers'
  | 'pourRender'
  | 'routeDragRemovedIds'
  | 'routingAnchors'
  | 'routingNetName'
  | 'selected'
  | 'selectedItems'
  | 'selectedPartIds'
  | 'selectionFocus'
  | 'silkRenderLive'
  | 'solidActivePours'
  | 'texts'
  | 'traces'
  | 'unfilledZones'
  | 'shownVias'
  | 'viaDisplay'
  | 'visibleLayers'
  | 'zones'
>;

/// KiCad's high-contrast dim for a via that does not reach the working layer.
const OFF_LAYER_VIA_OPACITY = 0.3;

// Cutouts in one mask are all opaque and share a paint color. A large plane
// can contain thousands; keep the exact geometry but paint bounded SVG paths.
const PourCutouts = memo(function PourCutouts({ items, box }: { box: PaintWindow | null; items: import('../types').PourKnockout[] }) {
  // Group nearby knock-outs so the rasterizer can skip entire paths
  // when only the newly exposed strip of copper needs to be painted.
  const groups = new Map<string, typeof items>();
  const step = box ? Math.max(4, (box.right - box.left) / 9) : 0;
  if (!box) groups.set('', items);
  else for (const cut of items) {
    if (!intersectsCutout(box, cut)) continue;
    const x = cut.kind === 'track' ? (cut.x1 + cut.x2) / 2 : cut.x;
    const y = cut.kind === 'track' ? (cut.y1 + cut.y2) / 2 : cut.y;
    const key = Math.floor(x / step) + ':' + Math.floor(y / step);
    const group = groups.get(key);
    if (group) group.push(cut);
    else groups.set(key, [cut]);
  }
  const paths = [];
  for (const groupItems of groups.values()) {
    for (let start = 0; start < groupItems.length; start += 128) {
      const solids: string[] = [];
      const tracks = new Map<number, string[]>();
      for (const cut of groupItems.slice(start, start + 128)) {
        if (cut.kind === 'track') {
          const group = tracks.get(cut.width) ?? [];
          group.push(`M${cut.x1},${cut.y1}L${cut.x2},${cut.y2}`);
          tracks.set(cut.width, group);
        } else if (cut.kind === 'rect') {
          if (cut.w > 0 && cut.h > 0)
            solids.push(`M${cut.x},${cut.y}h${cut.w}v${cut.h}h${-cut.w}Z`);
        } else if (cut.r > 0) {
          const diameter = cut.r * 2;
          solids.push(`M${cut.x - cut.r},${cut.y}a${cut.r},${cut.r} 0 1 1 ${diameter},0a${cut.r},${cut.r} 0 1 1 ${-diameter},0Z`);
        }
      }
      if (solids.length) paths.push(<path key={paths.length} d={solids.join(' ')} fill="#05080f" />);
      for (const [width, lines] of tracks)
        paths.push(<path key={paths.length} d={lines.join(' ')} fill="none" stroke="#05080f" strokeWidth={width} strokeLinecap="round" />);
    }
  }
  return <>{paths}</>;
});

const PourSpokes = memo(function PourSpokes({ items, color, solid }: {
  items: import('../types').PourSpoke[]; color: string; solid: boolean;
}) {
  // Preserve overlapping translucent spokes. Memoization also keeps these
  // primitives out of React reconciliation when only lettering changes.
  return <>{items.map((spoke, index) => <rect key={index} x={spoke.x} y={spoke.y}
    width={spoke.w} height={spoke.h} fill={color} fillOpacity={solid ? 1 : 0.9} />)}</>;
});

import {ink, type ColorSilk} from '../colorSilk';
type Options = {
  palette?: ColorSilk|null;
  controller: BoardView;
  project: PcbControllerParams['project'];
  partText: PartTextVisibility;
  activeSide: 'front' | 'back' | null;
  hoveredPinNumber: string | null;
  cursorScale: number;
  minLabelSize: number;
  box: PaintWindow | null;
  gpu: boolean;
  focusLayer: PcbLayerId | null;
  transparent: boolean;
};

// Moving between traces with no touched pads must not rebuild all
// footprint buffers and labels. Null still means no dimming at all.
const emptyIds: ReadonlySet<string> = new Set();

/** Memoized board artwork. Pointer previews and edit handles remain in the workspace. */
export function usePcbBoardLayers({ palette, controller, project, partText, activeSide, hoveredPinNumber, cursorScale, minLabelSize, box, gpu, transparent, focusLayer }: Options) {
  const labelText = useLabel();
  const fade = (layer: string) => layerOpacity(focusLayer, layer);
  const displayLayer = focusLayer ?? controller.activeLayer;
  const padDim = (rear: boolean, through?: boolean) => !!focusLayer && !(through
    ? focusLayer.endsWith('_copper') : focusLayer === (rear ? 'back_copper' : 'front_copper'));
  const viaAlpha = focusLayer ? LAYER_DIM : controller.viaDisplay.dimOffLayer ? OFF_LAYER_VIA_OPACITY : 1;
  const paintedTraces = useMemo(() => box ? controller.traces.filter(t => intersectsTrace(box, t)) : controller.traces,
    [box, controller.traces]);
  // While routing, emphasise only the active net: dim everything that doesn't
  // belong to it and ring the net's endpoints.
  const routingNetName = controller.routingNetName;
  const routingHighlightActive = routingNetName != null;
  const authoredSilk = useMemo(
    () => controller.drawings.filter(d => d.layer === 'silkscreen' || d.layer === 'silkscreen_back'),
    [controller.drawings],
  );
  const silkWithText = useMemo(() => [
    ...controller.silkRenderLive.filter((stroke) => !stroke.partId?.startsWith('pcb-text-')),
    ...controller.texts.filter((text) => isEditableText(text) && !text.hidden && text.layer.endsWith('silkscreen'))
      .flatMap((text) => text.strokes.map((stroke) => ({
        ...stroke, partId: text.id, side: text.layer === 'back_silkscreen' ? 'back' as const : 'front' as const,
      }))),
  ], [controller.silkRenderLive, controller.texts]);
  const authoredSilkIds = useMemo(() => new Set(authoredSilk.map(d => d.id)), [authoredSilk]);
  const routingOpacity = (netName?: string) =>
    routingHighlightActive && netName !== routingNetName ? 0.16 : 1;
  // The pads of the net being routed, keyed as the part render sees them;
  // every other pad fades while a route is in hand.
  // The same fade follows a copper selection, however it was made: only the
  // selected copper and the pads it lands on (or selected parts' pads) stay solid.
  const connectedHighlight = routingHighlightActive ? null : controller.selectionFocus;
  const routingPadKeys = useMemo(
    () => (routingHighlightActive
      ? new Set(controller.routingAnchors.map((anchor) => anchor.key))
      : !connectedHighlight ? null : connectedHighlight.padKeys.size ? connectedHighlight.padKeys : emptyIds),
    [routingHighlightActive, controller.routingAnchors, connectedHighlight],
  );
  const traceOpacity = (trace: { id: string; netName?: string }) => {
    if (controller.autoRouteRunning && trace.netName
        && (controller.autoRouteActiveNets === null || controller.autoRouteActiveNets.has(trace.netName))) {
      return 0.2;
    }
    return connectedHighlight ? (connectedHighlight.traceIds.has(trace.id) ? 1 : 0.16) : routingOpacity(trace.netName);
  };

  // Membership of the current multi-selection (marquee) plus the primary single
  // selection, so traces/vias/graphics all show a selected state.
  const selectedKeySet = new Set(controller.selectedItems.map((item) => `${item.kind}:${item.id}`));
  const isItemSelected = (kind: 'trace' | 'drawing' | 'via' | 'text', id: string) =>
    selectedKeySet.has(`${kind}:${id}`) || (controller.selected?.kind === kind && controller.selected.id === id);

  const geometrySelection = JSON.stringify([
    controller.selected?.kind === 'text' ? null : controller.selected,
    controller.selectedItems.filter(item => item.kind !== 'text'), controller.selectedPartIds,
  ]);
  const partLabels = useMemo(() => JSON.stringify((project?.board?.texts ?? [])
    .filter(text => text.owner_part_id).map(text => [text.owner_part_id, text.role])), [project?.board?.texts]);

  // The board itself — pours, mask, tracks, graphics, parts, vias, silk — is
  // thousands of SVG elements, and none of it depends on where the pointer is.
  // Rebuilt on every cursor move it cost ~35 ms a frame in the dev build on the
  // USB-hub board, so routing previews and the rubber band lagged the mouse.
  // Each block lists exactly what it reads; the selected track's endpoint
  // handles sit between the two blocks in paint order and stay live.
  // Keep static copper resident during selection. Composite the dimmed
  // planes once and draw only the highlighted items and handles in SVG.
  const accelerate = gpu && !transparent && !routingHighlightActive &&
    !controller.autoRouteRunning && !controller.routeDragRemovedIds.length;
  // Keep GPU buffers independent of the SVG label window. Pan and zoom
  // only change projection uniforms until copper or layer visibility changes.
  const traceLayers = useMemo(() => [...new Set(controller.traces.map(t => t.layer))]
    .filter(layer => controller.visibleLayers.has(layer))
    .sort((a, b) => Number(a === displayLayer) - Number(b === displayLayer)),
  [controller.traces, controller.visibleLayers, displayLayer]);
  const glTracks = useMemo(() => accelerate
    ? traceInstances(traceLayers.flatMap(layer => controller.traces.filter(t => t.layer === layer)), focusLayer) : null,
  [accelerate, controller.traces, traceLayers, focusLayer]);
  const planes = useMemo(() => controller.pourRender
    .filter(p => controller.visibleLayers.has(p.layer))
    .sort((a, b) => Number(a.layer === displayLayer) - Number(b.layer === displayLayer)),
  [controller.pourRender, controller.visibleLayers, displayLayer]);
  // Stale fills must keep their warning outlines at the correct depth.
  const glPours = useMemo(() => accelerate && planes.length && !planes.some(requiresSvgPour)
    ? pourInstances(planes, controller.solidActivePours ? controller.activeLayer : null, focusLayer) : null,
  [focusLayer, planes, accelerate, controller.solidActivePours, controller.activeLayer]);
  const pours = useMemo(() => (
    <>
                {!glPours && planes
                  .map((pour) => {
                    const pts = pour.outline.map(([x, y]) => `${x},${y}`).join(' ');
                    const color = layerColor(pour.layer);
                    // Solid active-layer pours read as one copper body with
                    // their tracks, as KiCad draws filled zones.
                    const solid = controller.solidActivePours && pour.layer === controller.activeLayer;
                    // Translucent enough that this layer's own tracks, drawn
                    // in the same colour, still stand out from the fill.
                    const fillOpacity = solid ? 1 : 0.3;
                    if (pour.regions) return <g key={`pour-${pour.id}`} className="pcb-pour" data-dim-layer={fade(pour.layer) < 1 || undefined} data-inactive={pour.layer !== controller.activeLayer || undefined} opacity={routingHighlightActive && pour.net !== routingNetName ? 0.3 : undefined}>
                      <path d={copperRegionPath(pour.regions)} fill={color} fillRule="evenodd" fillOpacity={fillOpacity} stroke="none">
                        <title>{`${pour.net} · KiCad saved copper · ${layerLongLabel(pour.layer)}`}</title>
                      </path>
                      {pour.fill_stale ? <polygon points={pts} fill="none" stroke="#f4b35e" strokeDasharray="6 4"><title>{labelText('zoneRefillRequired')}</title></polygon> : null}
                    </g>;
                    let minX = pour.outline[0]?.[0] ?? 0, maxX = minX;
                    let minY = pour.outline[0]?.[1] ?? 0, maxY = minY;
                    for (const [x, y] of pour.outline) {
                      minX = Math.min(minX, x); maxX = Math.max(maxX, x);
                      minY = Math.min(minY, y); maxY = Math.max(maxY, y);
                    }
                    const coverage = box ? pourCoverage(box, pour.outline) : 'edge';
                    // Limit offscreen mask buffers at reading scale without
                    // clipping the polygon or changing its edge coverage.
                    if (box) {
                      minX = Math.max(minX, box.left);
                      minY = Math.max(minY, box.top);
                      maxX = Math.min(maxX, box.right);
                      maxY = Math.min(maxY, box.bottom);
                      if (maxX <= minX || maxY <= minY) return null;
                    }
                    return (
                      <g key={`pour-${pour.id}`} className="pcb-pour" data-dim-layer={fade(pour.layer) < 1 || undefined} data-inactive={pour.layer !== controller.activeLayer || undefined} opacity={routingHighlightActive && pour.net !== routingNetName ? 0.3 : undefined}>
                        {/* A pour may be split into adjacent polygons. Stroking
                            each piece draws false copper along internal seams
                            and expands the visible copper beyond its outline.
                            Rasterize the polygon and its clip without fractional
                            edge coverage: separately antialiased touching edges
                            otherwise expose a dark hairline even after refill.
                            Keep round clearance cuts antialiased and never grow
                            the copper to cover the seam. */}
                        <polygon points={pts} fill={color} fillOpacity={fillOpacity} stroke="none" shapeRendering="crispEdges">
                          <title>{`${pour.net} pour · ${layerLongLabel(pour.layer)}`}</title>
                        </polygon>
                        {/* Knock-outs clear this pour only. A binary mask uses
                            the same pixel coverage as the fill; SVG clipPath
                            antialiases the shared edge even with crispEdges,
                            leaving a light seam inside a clearance hole. */}
                        {coverage === 'edge' && <mask id={`pour-clip-${pour.id}`} maskUnits="userSpaceOnUse"
                          x={minX} y={minY} width={maxX - minX} height={maxY - minY}>
                          <polygon points={pts} fill="white" shapeRendering="crispEdges" />
                        </mask>}
                        {coverage !== 'outside' && <g mask={coverage === 'edge' ? `url(#pour-clip-${pour.id})` : undefined}>
                          {pour.edgeClearance > 0 && (
                            <polygon points={pts} fill="none" stroke="#05080f" strokeWidth={2 * pour.edgeClearance} />
                          )}
                          <PourCutouts box={box} items={pour.knockouts} />
                        </g>}
                        <PourSpokes items={pour.spokes} color={color} solid={solid} />
                        {pour.fill_stale ? (
                          <polygon className="pcb-pour-stale-outline" points={pts} fill="none" stroke="#f4b35e" strokeDasharray="6 4" pointerEvents="none">
                            <title>{labelText('zonesAreOutdatedPressB')}</title>
                          </polygon>
                        ) : null}
                      </g>
                    );
                  })}

                {/* Fallback for a just-added pour not yet in the backend model:
                    show its outline until it is persisted/refreshed. */}
                {controller.zones
                  .filter(
                    (zone) =>
                      controller.visibleLayers.has(zone.layer) &&
                      !controller.pourRender.some((p) => p.id === zone.id),
                  )
                  .map((zone) => (
                    <polygon
                      key={`pour-fallback-${zone.id}`} opacity={fade(zone.layer)}
                      points={zone.outline.map(([x, y]) => `${x},${y}`).join(' ')}
                      fill={layerColor(zone.layer)}
                      fillOpacity={0.5}
                      stroke={layerColor(zone.layer)}
                      strokeOpacity={1}
                      strokeWidth="1.5"
                    />
                  ))}

                {/* A zone's outline as drawn, KiCad-style: it stays where it
                    was drawn (even past the board edge) while its copper is
                    cut to the board. */}
                {controller.zones
                  .filter((zone) => zone.drawnOutline && controller.visibleLayers.has(zone.layer))
                  .map((zone) => (
                    <polygon
                      key={`zone-drawn-${zone.id}`}
                      className="pcb-zone-drawn-outline"
                      data-zone-id={zone.id} opacity={fade(zone.layer)}
                      points={zone.drawnOutline!.map(([x, y]) => `${x},${y}`).join(' ')}
                      fill="none"
                      stroke={layerColor(zone.layer)}
                      strokeOpacity={zone.layer === controller.activeLayer ? 0.95 : 0.45}
                      strokeWidth={1.5 * cursorScale}
                      pointerEvents="none"
                    >
                      <title>{`${zone.netName} zone · ${layerLongLabel(zone.layer)}`}</title>
                    </polygon>
                  ))}

                {/* An outline-only zone pours nothing: a dashed outline marks
                    where its copper will go once it is filled. */}
                {controller.unfilledZones
                  .filter((zone) => controller.visibleLayers.has(zone.layer))
                  .map((zone) => (
                    <polygon
                      key={`zone-unfilled-${zone.id}`}
                      className="pcb-zone-unfilled-outline"
                      data-zone-id={zone.id} opacity={fade(zone.layer)}
                      points={(zone.drawnOutline ?? zone.outline).map(([x, y]) => `${x},${y}`).join(' ')}
                      fill={layerColor(zone.layer)}
                      fillOpacity={0.04}
                      stroke={layerColor(zone.layer)}
                      strokeOpacity={zone.layer === controller.activeLayer ? 0.95 : 0.5}
                      strokeWidth={1.5 * cursorScale}
                      strokeDasharray={`${10 * cursorScale} ${6 * cursorScale}`}
                      pointerEvents="none"
                    >
                      <title>{`${zone.netName} zone (ベタ未適用) · ${layerLongLabel(zone.layer)}`}</title>
                    </polygon>
                  ))}

                {/* Keep-outs: outline only, so the copper beneath stays readable. */}
                {(project?.board?.keepouts ?? [])
                  .filter((keepout) => keepout.layers.some((layer) => controller.visibleLayers.has(layer as PcbLayerId)))
                  .map((keepout) => {
                    const kinds = [
                      keepout.forbid_parts && 'parts',
                      keepout.forbid_traces && 'tracks',
                      keepout.forbid_vias && 'vias',
                      keepout.forbid_pours && 'pours',
                    ].filter(Boolean).join(', ');
                    return (
                      <polygon
                        key={`keepout-${keepout.id}`}
                        className="pcb-keepout" opacity={focusLayer && !keepout.layers.includes(focusLayer) ? LAYER_DIM : undefined}
                        points={keepout.outline.map(([x, y]) => `${x},${y}`).join(' ')}
                      >
                        <title>{`Keep-out ${keepout.id}: no ${kinds} on ${keepout.layers.join(', ')}${keepout.reason ? ` — ${keepout.reason}` : ''}`}</title>
                      </polygon>
                    );
                  })}

    </>
  ), [labelText,focusLayer, planes, glPours, controller.pourRender, controller.visibleLayers, controller.activeLayer, controller.solidActivePours,
    controller.zones, controller.unfilledZones, routingHighlightActive, routingNetName, cursorScale, box, project?.board?.keepouts]);

  const trackLabels = useMemo(() => partText.netNames ? paintedTraces
    .filter(item => item.netName && controller.visibleLayers.has(item.layer) && !controller.routeDragRemovedIds.includes(item.id))
    .flatMap(item => trackNameLabels(item.x1, item.y1, item.x2, item.y2, item.width, shortNetName(item.netName!))
      .filter(label => label.size >= minLabelSize)
      .map((label, index) => ({ item, label, index }))) : [],
  [partText.netNames, paintedTraces, controller.visibleLayers, controller.routeDragRemovedIds, minLabelSize]);
  const boardBelowHandles = useMemo(() => (
    <>
                {/* One group per copper layer, the active layer last so it reads
                    on top. The see-through view fades each group as a whole,
                    so a layer's own overlapping segments do not darken where
                    they join, and the layers below show through it. */}
                {(!glTracks || !!connectedHighlight?.traceIds.size) && traceLayers
                  .map((layer) => (
                    <g key={`traces-${layer}`} className="pcb-trace-layer" data-dim-layer={fade(layer) < 1 || undefined} data-inactive={layer !== controller.activeLayer || undefined}>
                      {!glTracks && controller.traces.length > 2000 && tracePaths(paintedTraces.filter(item => item.layer === layer && !controller.routeDragRemovedIds.includes(item.id) && !isItemSelected('trace', item.id)), traceOpacity).map(path => (
                        <path key={path.key} d={path.d} fill="none" stroke={layerColor(layer)} strokeWidth={path.width} opacity={path.opacity} strokeLinecap="round" />
                      ))}
                      {paintedTraces
                        .filter((item) => item.layer === layer && !controller.routeDragRemovedIds.includes(item.id) && ((!glTracks && controller.traces.length <= 2000) || isItemSelected('trace', item.id)))
                        .map((item) => (
                          <path
                            key={item.id}
                            fill="none"
                            d={traceCommand(item)}
                            stroke={layerColor(item.layer)}
                            strokeWidth={item.width}
                            strokeLinecap="round"
                            opacity={traceOpacity(item)}
                            data-trace-id={item.id} data-net={item.netName} data-net-active={routingHighlightActive && item.netName===routingNetName || undefined}
                            data-selected={isItemSelected('trace', item.id) || undefined}
                            className={isItemSelected('trace', item.id) ? 'pcb-segment-selected pcb-trace-selected' : undefined}
                          />
                        ))}
                    </g>
                  ))}

                {controller.copperGraphicsLive.filter(item => controller.visibleLayers.has(item.layer)).map(item => (
                  <line key={item.id} opacity={fade(item.layer)} x1={item.x1} y1={item.y1} x2={item.x2} y2={item.y2}
                    stroke={layerColor(item.layer)} strokeWidth={item.width} strokeLinecap="round" pointerEvents="none">
                    <title>{labelText('footprintCopperInterNetConnections')}</title>
                  </line>
                ))}

                {/* Net names along the tracks, inside the copper, as KiCad draws them. */}
                {partText.netNames ? (
                  <g className="pcb-track-net-labels" pointerEvents="none">
                    {trackLabels.map(({ item, label, index }) => (
                      <text
                        key={`${item.id}-net-${index}`}
                        transform={`translate(${label.x} ${label.y}) rotate(${label.angle})`}
                        textAnchor="middle"
                        dominantBaseline="central"
                        className="pcb-track-net-label"
                        style={{ fontSize: `${label.size.toFixed(2)}px` }}
                        opacity={fade(item.layer) * traceOpacity(item)}
                      >
                        {shortNetName(item.netName!)}
                      </text>
                    ))}
                  </g>
                ) : null}

                {controller.autoRoutePartial && controller.autoRoutePartial.traces.length > 0 ? (
                  <g className="pcb-live-route" pointerEvents="none">
                    {controller.autoRoutePartial.traces
                      .filter((t) => controller.visibleLayers.has(t.layer as PcbLayerId))
                      .map((t, index) => (
                          <line
                            key={`live-trace-${index}`}
                            x1={t.x1}
                            y1={t.y1}
                            x2={t.x2}
                            y2={t.y2}
                            stroke={layerColor(t.layer as PcbLayerId) ?? '#c4b5fd'}
                            strokeWidth={Math.max(2, t.width)}
                            strokeLinecap="round"
                            strokeDasharray="6 3"
                          />
                        ))}
                  </g>
                ) : null}

                {controller.drawings
                  .filter((item) => !authoredSilkIds.has(item.id) && controller.visibleLayers.has(item.layer))
                  .map((item) => (
                    <line
                      key={item.id}
                      x1={item.x1}
                      y1={item.y1}
                      x2={item.x2}
                      y2={item.y2}
                      stroke={layerColor(item.layer)}
                      strokeWidth={item.width}
                      strokeDasharray={item.layer === 'board_outline' ? '0' : '5 4'}
                      data-graphic-id={item.id} opacity={fade(item.layer)}
                      data-selected={isItemSelected('drawing', item.id) || undefined}
                      className={isItemSelected('drawing', item.id) ? 'pcb-segment-selected pcb-graphic-selected' : undefined}
                    />
                  ))}

    </>
  // eslint-disable-next-line react-hooks/exhaustive-deps
  ), [labelText,
    focusLayer, controller.activeLayer, controller.autoRouteActiveNets, controller.autoRoutePartial, controller.autoRouteRunning, controller.drawings,
    glTracks, traceLayers, trackLabels, paintedTraces, controller.traces.length, controller.routeDragRemovedIds, controller.copperGraphicsLive, controller.visibleLayers,
    geometrySelection, cursorScale, minLabelSize, routingNetName, authoredSilkIds, connectedHighlight, partText.netNames,
  ]);

  // Trace ends whose only same-net contact is a pour, classified by the
  // backend with the DFM_DANGLING_TRACE rule. Its own memo block: it changes
  // with the copper and the zoom (hairline outline), never with the pointer.
  const pourEntryMarks = useMemo(() => {
    if (!controller.pourEntryMarkers) return null;
    const entries = livePourEntries(controller.pourEntries, controller.traces, controller.visibleLayers);
    if (entries.length === 0) return null;
    const outline = 0.9 * cursorScale;
    return (
      <g className="pcb-pour-entries">
        {entries.map((entry) => {
          // A diamond, not a disc: round marks on this canvas are vias and
          // pads. Sized inside the track's own round cap, so it marks the
          // joint without widening the copper the user reads.
          const h = Math.max(entry.width * 0.32, 1.6 * cursorScale);
          return (
            <polygon
              key={`pour-entry-${entry.trace_id}-${entry.x}-${entry.y}`}
              className="pcb-pour-entry"
              data-inactive={entry.layer !== controller.activeLayer || undefined}
              data-trace-id={entry.trace_id}
              points={`${entry.x},${entry.y - h} ${entry.x + h},${entry.y} ${entry.x},${entry.y + h} ${entry.x - h},${entry.y}`}
              strokeWidth={outline}
              opacity={fade(entry.layer) * traceOpacity({ id: entry.trace_id, netName: entry.net })}
            >
              <title>{pourEntryTitle(entry, layerLongLabel(entry.layer))}</title>
            </polygon>
          );
        })}
      </g>
    );
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    controller.pourEntryMarkers, controller.pourEntries, controller.traces, controller.visibleLayers,
    focusLayer, controller.activeLayer, cursorScale, routingNetName, connectedHighlight,
  ]);

  const pin1Marks = useMemo(() => controller.parts
    .filter((item) => controller.visibleLayers.has(item.layer) && controller.isPartShown(item))
    .flatMap((item) => {
      const shape = controller.getPartFootprintGeometry(item.footprint);
      const pin1 = shape?.pads[0];
      if (!shape || !pin1) return [];
      const point = transformFootprintPoint(shape, item, pin1.x + pin1.w / 2, pin1.y - 3);
      // Part-local after rotate/flip: offset by the part's origin.
      return [{ key: item.id, x: item.x + point.x, y: item.y + point.y }];
    }), [controller.parts, controller.visibleLayers, controller.getPartFootprintGeometry, controller.partSides]);

  // Every name a hidden side's part goes by, so its silkscreen hides with it.
  const hiddenPartKeys = useMemo(() => new Set(controller.parts
    .filter((part) => !controller.isPartShown(part))
    .flatMap((part) => [part.id, part.componentId, part.componentPath].filter((key): key is string => Boolean(key)))),
  // eslint-disable-next-line react-hooks/exhaustive-deps
  [controller.parts, controller.partSides]);

  // At overview scale, composite each stack once, with the working layer
  // on top. Picking still uses every original via in the controller.
  const viaOverview = controller.shownVias.length > 1000 && minLabelSize > 1.5;
  const compactVias = viaOverview && (accelerate || (!connectedHighlight && controller.selected?.kind !== 'via'
    && !controller.selectedItems.some(item => item.kind === 'via')));
  const stacks = useMemo(() => {
    if (!compactVias) return null;
    const byPosition = new Map<string, BoardView['shownVias'][number]>();
    for (const via of controller.shownVias) {
      const key = [via.x, via.y, via.diameter, via.drill].join(',');
      if (!byPosition.has(key) || viaReachesLayer(via, displayLayer)) byPosition.set(key, via);
    }
    return [...byPosition.values()];
  }, [compactVias, controller.shownVias, displayLayer]);
  const overview = useMemo(() => {
    if (!stacks || accelerate) return null;
    const groups = new Map<string, { left: string[]; right: string[]; holes: string[]; rings: string[];
      kind: ReturnType<typeof viaDisplayKind>; start: PcbLayerId; end: PcbLayerId; width: number; dim: boolean }>();
    for (const via of stacks) {
      const { x, y } = via;
      const kind = viaDisplayKind(via);
      const [start, end] = viaLayerSpan(via);
      const dim = viaAlpha < 1 && !viaReachesLayer(via, displayLayer);
      const r = Math.max(1.5, (via.diameter ?? 12) / 2);
      const h = Math.max(0.6, Math.min(r - 0.8, (via.drill ?? 5) / 2));
      const key = [kind, start, end, dim, r].join(',');
      if (!groups.has(key)) groups.set(key, { left: [], right: [], holes: [], rings: [], kind, start, end, width: Math.max(0.25, r * 0.22), dim });
      const group = groups.get(key)!;
      const circle = (radius: number) => `M${x-radius},${y}a${radius},${radius} 0 1 0 ${2*radius},0a${radius},${radius} 0 1 0 ${-2*radius},0Z`;
      group.rings.push(circle(r));
      group.holes.push(circle(h));
      if (kind !== 'through') {
        const halves = viaHalfPaths(x, y, r);
        group.left.push(halves.left);
        group.right.push(halves.right);
      }
    }
    return [...groups].sort(([,a],[,b]) => Number(b.dim) - Number(a.dim)).map(([key, g]) =>
      <g key={key} opacity={g.dim ? viaAlpha : undefined}>
        {g.kind === 'through' ? <path d={g.rings.join('')} className="pcb-via-ring" /> : <>
          <path d={g.left.join('')} fill={layerColor(g.start)} className="pcb-via-land" />
          <path d={g.right.join('')} fill={layerColor(g.end)} className="pcb-via-land" />
          <path d={g.rings.join('')} fill="none" stroke={viaKindColor(g.kind)} strokeWidth={g.width} className="pcb-via-land" />
        </>}
        <path d={g.holes.join('')} className="pcb-via-hole" />
      </g>);
  }, [stacks, accelerate, displayLayer, viaAlpha]);

  // Keep full via titles and net text at reading scale, but mount only
  // nearby detail. Quantize the bounds so small pans can reuse the artwork.
  const viaLabels = useMemo(() => controller.shownVias.length > 1000 && !compactVias && partText.netNames
    ? readableViaLabels(controller.shownVias, displayLayer) : null,
  [controller.shownVias, compactVias, partText.netNames, displayLayer]);

  const orderedVias = useMemo(() => (stacks ?? controller.shownVias)
    .map(via => ({ via, onLayer: viaReachesLayer(via, displayLayer) }))
    .sort((a, b) => Number(a.onLayer) - Number(b.onLayer)),
  [stacks, controller.shownVias, displayLayer]);
  // Changing the selected trace preserves via geometry and label visibility.
  // Only the first copper selection (or clearing it) changes the fade.
  const viaSelection = JSON.stringify([
    controller.selected?.kind === 'via' ? controller.selected.id : null,
    controller.selectedItems.filter(item => item.kind === 'via').map(item => item.id),
  ]);
  const viaFocus = connectedHighlight?.viaIds.size ? connectedHighlight.viaIds : null;
  const dimVias = !!connectedHighlight;
  const detailVias = useMemo(() => {
    if (compactVias) {
      // A selected via may be buried below another member of the stack.
      return viaFocus ? controller.shownVias
        .filter(via => viaFocus.has(via.id))
        .map(via => ({ via, onLayer: viaReachesLayer(via, displayLayer) })) : [];
    }
    if (!box) return orderedVias;
    return orderedVias.filter(({ via: v }) => {
      const margin = Math.max(8, (v.diameter ?? 12) / 2);
      const textWidth = partText.netNames && (viaLabels === null || viaLabels.has(v.id) || isItemSelected('via', v.id))
        ? (v.netName?.length ?? 0) * 4 : 0;
      return v.x >= box.left - margin - textWidth && v.x <= box.right + margin &&
        v.y >= box.top - margin && v.y <= box.bottom + margin;
    });
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [orderedVias, compactVias, box, partText.netNames, viaLabels, viaSelection, viaFocus, controller.shownVias, displayLayer]);

  const glVias = useMemo(() => accelerate
    ? viaInstances(orderedVias, viaAlpha) : null,
  [accelerate, orderedVias, viaAlpha]);

  // Keep the part order identical in both renderers, including drills and
  // overlapping footprints. Only text and missing-part markers stay in SVG.
  const visibleParts = useMemo(() => controller.parts
    .filter(item => controller.visibleLayers.has(item.layer) && controller.isPartShown(item))
    .sort((a, b) => Number(isBackSidePart(b)) - Number(isBackSidePart(a))),
  // eslint-disable-next-line react-hooks/exhaustive-deps
  [controller.parts, controller.visibleLayers, controller.partSides]);
  const selectedParts = useMemo(() => {
    const ids = new Set(controller.selectedPartIds);
    for (const item of controller.selectedItems) if (item.kind === 'part') ids.add(item.id);
    if (controller.selected?.kind === 'part') ids.add(controller.selected.id);
    return ids.size ? ids : emptyIds;
  }, [controller.selectedPartIds, controller.selectedItems, controller.selected]);
  const padBuffer = useMemo(() => accelerate && visibleParts.length
    ? preparePads(visibleParts, controller.getPartFootprintGeometry, controller.visibleLayers.has('front_copper'),
      controller.visibleLayers.has('back_copper'), activeSide === 'back',
      { selectedParts, hoveredPinNumber, layer: focusLayer }) : null,
  [focusLayer, accelerate, visibleParts, controller.getPartFootprintGeometry, controller.visibleLayers, activeSide, selectedParts, hoveredPinNumber]);
  const glPads = useMemo(() => padBuffer?.(routingPadKeys) ?? null, [padBuffer, routingPadKeys]);
  // A new copper selection changes label opacity, never the pin layout.
  // Reuse SVG elements so React can skip unchanged labels on dense BGAs.
  const partLayouts = useMemo(() => visibleParts.map(item => {
      const shape = controller.getPartFootprintGeometry(item.footprint);
      if (!shape) return { item, layout: null };
      const rotation = item.rotation ?? 0;
      // Labels stay upright: transform their anchor in maths instead of SVG.
      const labelPoint = (lx: number, ly: number) =>
        transformFootprintPoint(shape, item, lx, ly);
      const bounds = transformedFootprintAabb(shape, item);
      const nearPad = (pad: (typeof shape.pads)[number]) => {
        if (!box) return true;
        const center = labelPoint(pad.x + pad.w / 2, pad.y + pad.h / 2);
        const x = item.x + center.x;
        const y = item.y + center.y;
        const radius = Math.hypot(pad.w, pad.h) / 2;
        return x >= box.left - radius && x <= box.right + radius &&
          y >= box.top - radius && y <= box.bottom + radius;
      };
      const artwork = footprintPadArtwork(shape.pads, isBackSidePart(item),
        controller.visibleLayers.has('front_copper'), controller.visibleLayers.has('back_copper'), activeSide === 'back');
      const labels = !partText.padNumbers && !partText.netNames ? [] : artwork.labels.map((pad, index) => {
        if (!nearPad(pad)) return null;
        const pin = String(pad.pin).trim();
        const padKey = `${item.componentPath ?? item.componentId}:${pin}`;
        const net = partText.netNames ? controller.padNets.get(padKey) : undefined;
        const free = artwork.thermalLabels.get(pad);
        const layout = padTextLayout(
          partText.padNumbers ? pin : null,
          net ? shortNetName(net) : null,
          ...(free ? [free.size, free.size] as const :
            ((rotation + (pad.angle ?? 0)) % 180 + 180) % 180 === 90 ? [pad.h, pad.w] as const : [pad.w, pad.h] as const),
        );
        const pinLabel = layout.pin && layout.pin.size >= minLabelSize ? layout.pin : null;
        const netLabel = layout.net && layout.net.size >= minLabelSize ? layout.net : null;
        if (!pinLabel && !netLabel) return null;
        const center = labelPoint(free?.x ?? pad.x + pad.w / 2, free?.y ?? pad.y + pad.h / 2);
        const transform = `translate(${center.x} ${center.y})${layout.rotate ? ` rotate(${layout.rotate})` : ''}`;
        const key = `${item.id}-label-${pad.pin}-${index}`;
        // Most dense lands have a single readable line. Apply
        // its transform directly without a grouping node.
        const single = !pinLabel || !netLabel;
        const attrs = single ? { transform } : {};
        const number = pinLabel && (
          <text key={key} {...attrs} y={pinLabel.offset} textAnchor="middle"
            dominantBaseline="middle" className="pcb-pad-pin-label"
            style={{ fontSize: `${pinLabel.size.toFixed(2)}px` }}>{pin}</text>
        );
        const name = netLabel && net && (
          <text key={key + '-net'} {...attrs} y={netLabel.offset} textAnchor="middle"
            dominantBaseline="middle" className="pcb-pad-net-label"
            style={{ fontSize: `${netLabel.size.toFixed(2)}px` }}>{shortNetName(net)}</text>
        );
        const normal = single ? number || name : <g key={key} transform={transform}>
          {number}{name}
        </g>;
        if (!normal) return null;
        return { padKey, rear: isBackSidePart(item) !== !!pad.oppositeSide, through: pad.platedThrough, normal, dim: cloneElement(normal, { opacity: LAYER_DIM }) };
      });
      return { item, layout: { shape, bounds, nearPad, artwork, labels } };
    }), [visibleParts, controller.getPartFootprintGeometry, controller.visibleLayers, activeSide,
      box, partText.padNumbers, partText.netNames, controller.padNets, minLabelSize]);
  const components = useMemo(() => (
    <>
                {partLayouts.map(({ item, layout }) => {
                    const isSelected = selectedParts.has(item.id);
                    if (!layout) {
                      // Real geometry not loaded yet (or backend unreachable):
                      // draw a placeholder instead of an invented footprint.
                      const failed = controller.geometryErrors.includes(item.footprint);
                      const unassigned = isFootprintUnassigned(item.footprint);
                      return (
                        <g key={item.id} data-part-id={item.id} className={`pcb-part${isSelected ? ' pcb-part-selected' : ''}`} transform={`translate(${item.x}, ${item.y})`}>
                          {unassigned && <title>{item.refdes} {labelText('noFootprintAssigned')}</title>}
                          <rect x={-15} y={-10} width={30} height={20} rx={2} className={`pcb-part-missing${failed || unassigned ? ' pcb-part-missing-failed' : ''}`} />
                          <text x={0} y={0} textAnchor="middle" dominantBaseline="middle" className="pcb-part-missing-icon">
                            {unassigned ? '—' : failed ? '⚠' : '⏳'}
                          </text>
                          {partText.refdes && !project?.board?.texts?.some((text) => text.owner_part_id === item.id && text.role === 'reference') ? (
                            <text x={0} y={20} textAnchor="middle" className="pcb-layer-subtext" opacity={fade('parts_name')}>
                              {item.refdes}
                            </text>
                          ) : null}
                        </g>
                      );
                    }
                    const { shape, bounds, nearPad, artwork, labels } = layout;
                    const centerX = shape.width / 2;
                    const centerY = shape.height / 2;
                    const rotation = item.rotation ?? 0;
                    const flipped = item.flipped ?? false;
                    // rotate then flip (SVG applies the rightmost transform first).
                    const partTransform = [
                      `translate(${item.x}, ${item.y})`,
                      rotation ? `rotate(${rotation} ${centerX} ${centerY})` : '',
                      flipped ? `translate(${2 * centerX} 0) scale(-1 1)` : '',
                    ]
                      .filter(Boolean)
                      .join(' ');
                    return (
                      <g
                        key={item.id}
                        className={`pcb-part${isBackSidePart(item) ? ' pcb-part-back' : ''}${isSelected ? ' pcb-part-selected' : ''}`}
                        data-part-id={item.id}
                        data-inactive={(activeSide !== null && (isBackSidePart(item) ? 'back' : 'front') !== activeSide) || undefined}
                        data-locked={item.locked || undefined}
                      >
                      {!glPads && <g transform={partTransform} className={flipped ? 'pcb-part-flipped' : undefined}>
                        {item.locked ? (
                          <rect
                            x="1"
                            y="1"
                            width={shape.width - 2}
                            height={shape.height - 2}
                            rx="8"
                            className="pcb-part-locked-outline"
                          >
                            <title>{`Locked${item.lockReason ? `: ${item.lockReason}` : ''}`}</title>
                          </rect>
                        ) : null}
                        <rect
                          x={shape.bodyX}
                          y={shape.bodyY}
                          width={shape.bodyW}
                          height={shape.bodyH}
                          rx={shape.bodyRound}
                          className="pcb-part-body" opacity={fade('parts_name')}
                        />
                        <g className="pcb-part-pads">
                        {artwork.copper.map((pad, index) => {
                          if (!nearPad(pad)) return null;
                          const isHoveredPad = isSelected && hoveredPinNumber !== null && String(pad.pin) === hoveredPinNumber;
                          const padDimmed = routingPadKeys !== null
                            && !routingPadKeys.has(`${item.componentPath ?? item.componentId}:${String(pad.pin).trim()}`);
                          const backCopper = !pad.platedThrough && isBackSidePart(item) !== Boolean(pad.oppositeSide);
                          const padClass = `pcb-part-pad ${pad.platedThrough ? 'pcb-part-pad-through' : 'pcb-part-pad-smd'}${backCopper ? ' pcb-pad-back-copper' : ''}${artwork.compound.has(pad) ? ' pcb-pad-compound' : ''} ${isHoveredPad ? 'pcb-part-pad-hovered' : ''}${padDimmed || padDim(backCopper, pad.platedThrough) ? ' pcb-part-pad-dimmed' : ''}`;
                          const cx = pad.x + pad.w / 2;
                          const cy = pad.y + pad.h / 2;
                          const rotation = pad.angle ?? 0;
                          const shapeKind = resolvePadShape(pad as RenderPad);
                          const transform = rotation === 0 ? undefined : `rotate(${rotation.toFixed(2)} ${cx.toFixed(2)} ${cy.toFixed(2)})`;
                          if (shapeKind === 'right_triangle') {
                            const points = [[pad.x, pad.y], [pad.x + pad.w, pad.y], [pad.x, pad.y + pad.h]];
                            return <polygon key={`${item.id}-${pad.pin}-${index}`} points={points.map(p => p.join(',')).join(' ')} transform={transform} className={padClass} />;
                          }
                          if (shapeKind === 'circle') {
                            return (
                              <circle
                                key={`${item.id}-${pad.pin}-${index}`}
                                cx={cx}
                                cy={cy}
                                r={Math.min(pad.w, pad.h) / 2}
                                className={padClass}
                              />
                            );
                          }
                          if (shapeKind === 'oval' || shapeKind === 'roundrect') {
                            const radius = Math.min(pad.w, pad.h) * (shapeKind === 'oval'
                              ? 0.5 : Math.max(0, Math.min(0.5, pad.roundrectRatio ?? 0.25)));
                            return (
                              <rect
                                key={`${item.id}-${pad.pin}-${index}`}
                                x={pad.x}
                                y={pad.y}
                                width={pad.w}
                                height={pad.h}
                                rx={radius}
                                transform={transform}
                                className={padClass}
                              />
                            );
                          }
                          return (
                            <rect
                              key={`${item.id}-${pad.pin}-${index}`}
                              x={pad.x}
                              y={pad.y}
                              width={pad.w}
                              height={pad.h}
                              rx={0}
                              transform={transform}
                              className={padClass}
                            />
                          );
                        })}
                        {shape.pads
                          .filter((pad) => pad.platedThrough || isNonPlatedHole(pad))
                          .map((pad, index) => {
                            const cx = pad.x + pad.w / 2;
                            const cy = pad.y + pad.h / 2;
                            const rotation = pad.angle ?? 0;
                            const holeWidth = Math.max(0.8, pad.holeWidth ?? pad.holeDiameter ?? Math.min(pad.w, pad.h) * 0.45);
                            const holeHeight = Math.max(0.8, pad.holeHeight ?? pad.holeDiameter ?? holeWidth);
                            const holeShape = (pad.holeShape ?? (Math.abs(holeWidth - holeHeight) < 0.05 ? 'circle' : 'oval')).toLowerCase();
                            const transform = rotation === 0 ? undefined : `rotate(${rotation.toFixed(2)} ${cx.toFixed(2)} ${cy.toFixed(2)})`;
                            if (holeShape === 'oval') {
                              return (
                                <ellipse
                                  key={`${item.id}-drill-${pad.pin}-${index}`}
                                  cx={cx}
                                  cy={cy}
                                  rx={holeWidth / 2}
                                  ry={holeHeight / 2}
                                  transform={transform}
                                  className="pcb-part-pad-hole"
                                />
                              );
                            }
                            return (
                              <circle
                                key={`${item.id}-drill-${pad.pin}-${index}`}
                                cx={cx}
                                cy={cy}
                                r={Math.min(holeWidth, holeHeight) / 2}
                                className="pcb-part-pad-hole"
                              />
                            );
                          })}
                        </g>
                      </g>}
                      <g transform={`translate(${item.x}, ${item.y})`}>
                        {labels.map(label => label && (padDim(label.rear, label.through) || routingPadKeys && !routingPadKeys.has(label.padKey)
                          ? label.dim : label.normal))}
                        {partText.refdes && !project?.board?.texts?.some((text) => text.owner_part_id === item.id && text.role === 'reference') ? (
                          <text x={bounds.minX} y={bounds.minY - 3} className="pcb-layer-text" opacity={fade('parts_name')}>
                            {item.refdes}
                          </text>
                        ) : null}
                        {partText.footprint && !project?.board?.texts?.some((text) => text.owner_part_id === item.id) ? (
                          <text x={bounds.minX} y={bounds.maxY + 6} className="pcb-layer-subtext" opacity={fade('parts_name')}>
                            <title>{item.footprint}</title>
                            {item.footprint.includes(':') ? item.footprint.split(':').slice(1).join(':') : item.footprint}
                          </text>
                        ) : null}
                      </g>
                      </g>
                    );
                  })}

    </>
  // eslint-disable-next-line react-hooks/exhaustive-deps
  ), [labelText,focusLayer, partLayouts, glPads, selectedParts, controller.geometryErrors, hoveredPinNumber,
    partText, routingPadKeys, activeSide, partLabels]);

  const viaTargets = useMemo(() => glVias && !compactVias ? topViaTargets(detailVias) : null,
    [glVias, compactVias, detailVias]);
  const viaArt = useMemo(() => (
    <>
                {/* Only vias whose kind is shown and that reach a visible
                    layer; those reaching the working layer are drawn last so
                    a stack of microvias shows the one being worked on. */}
                {overview ?? (detailVias
                  .map(({ via, onLayer }) => {
                    const viaSelected = isItemSelected('via', via.id);
                    // Selection fade, then KiCad's high-contrast dim for a via
                    // that does not reach the working layer.
                    const focusOpacity = dimVias && !viaFocus?.has(via.id) ? 0.16 : 1;
                    const opacity = focusOpacity * (!onLayer && !viaSelected ? viaAlpha : 1);
                    const showLabel = partText.netNames && (viaSelected || (3.5 >= minLabelSize && (!viaLabels || viaLabels.has(via.id))));
                    const target = viaSelected || !viaTargets || viaTargets.has(via.id);
                    if (!target && !(showLabel && via.netName)) return null;
                    return <ViaArtwork gpu={!!glVias && !viaSelected} target={target} key={via.id} via={via}
                      viaSelected={viaSelected} opacity={opacity} showLabel={showLabel} />;
                  }))}

                {controller.autoRoutePartial && controller.autoRoutePartial.vias.length > 0 ? (
                  <g className="pcb-live-route">
                    {controller.autoRoutePartial.vias.map((via, index) => {
                      const outerRadius = Math.max(1.5, via.diameter / 2);
                      const holeRadius = Math.max(0.6, Math.min(outerRadius - 0.8, via.drill / 2));
                      return (
                        <g key={`live-via-${index}`}>
                          <circle cx={via.x} cy={via.y} r={outerRadius} className="pcb-live-route-via-ring" />
                          <circle cx={via.x} cy={via.y} r={holeRadius} className="pcb-via-hole" />
                        </g>
                      );
                    })}
                  </g>
                ) : null}

    </>
  // eslint-disable-next-line react-hooks/exhaustive-deps
  ), [
    viaTargets, glVias, compactVias, detailVias, overview, viaLabels, controller.autoRoutePartial, viaSelection,
    viaAlpha, partText.netNames, minLabelSize, dimVias, viaFocus,
  ]);

  const boardAboveHandles = useMemo(() => (
    <>
                {viaArt}
                {/* Non-manufacturing text uses the same saved KiCad vectors; physical silk comes from render-model. */}
                {controller.texts.filter((text) => !isEditableText(text) && !text.hidden && !text.layer.endsWith('silkscreen') && !text.layer.endsWith('_mask')).map((text) => {
                  const part = text.owner_part_id ? controller.parts.find((p) => p.id === text.owner_part_id) : undefined;
                  if (text.owner_part_id && !part) return null;
                  const back = part && (part.layer === 'back_copper' || part.flipped);
                  const opposite: Record<string, string> = { front_fab: 'back_fab', back_fab: 'front_fab' };
                  const layer = (back ? (opposite[text.layer] ?? text.layer) : text.layer) as PcbLayerId;
                  if (!controller.visibleLayers.has(layer)) return null;
                  const shape = part ? controller.getPartFootprintGeometry(part.footprint) : undefined;
                  const cx = (shape?.width ?? 0) / 2, cy = (shape?.height ?? 0) / 2;
                  const transform = part ? `translate(${part.x},${part.y}) rotate(${part.rotation ?? 0} ${cx} ${cy}) ${part.flipped ? `translate(${2 * cx} 0) scale(-1 1)` : ''}` : undefined;
                  return <g key={text.id} opacity={fade(layer)} transform={transform}><title>{text.shown_text}</title>{text.strokes.map((stroke,i) => <polyline key={i} points={stroke.points.map(([x,y]) => `${x},${y}`).join(' ')} fill="none" stroke="#b9c4ce" strokeWidth={stroke.width} strokeLinecap="round" strokeLinejoin="round" />)}</g>;
                })}

                {controller.texts.filter((text)=>isEditableText(text) && !text.hidden && controller.visibleLayers.has(textLayerId(text.layer))).map((text)=>(
                  <g key={text.id} className={`pcb-board-text${isItemSelected('text',text.id) ? ' pcb-board-text-selected pcb-graphic-selected' : ''}`} data-selected={isItemSelected('text',text.id) || undefined} data-text-id={text.id} opacity={fade(textLayerId(text.layer))} data-layer={text.layer}>
                    <title>{text.shown_text}</title>
                    {text.strokes.map((stroke,i)=><polyline key={i} points={stroke.points.map(([x,y])=>`${x},${y}`).join(' ')} fill="none" stroke={palette && text.layer.endsWith('silkscreen') ? ink(palette,text.layer==='back_silkscreen'?'back':'front',text.id) : layerColor(textLayerId(text.layer))} strokeWidth={stroke.width} strokeLinecap="round" strokeLinejoin="round" />)}
                  </g>
                ))}

                {/* Silkscreen, computed by the backend from the footprints'
                    F.SilkS / B.SilkS graphics and clipped off the pads. Strokes
                    belonging to a part follow its live placement/rotation/side
                    until the matching server-rendered frame arrives. */}
                {controller.silkRenderLive
                  .filter((stroke) => !authoredSilkIds.has(stroke.partId ?? '') && !stroke.partId?.startsWith('pcb-text-'))
                  .filter((stroke) => !hiddenPartKeys.has(stroke.partId ?? ''))
                  .filter((stroke) =>
                    controller.visibleLayers.has(stroke.side === 'back' ? 'silkscreen_back' : 'silkscreen'),
                  )
                  .map((stroke, index) => (
                    <polyline
                      key={`silk-${index}`}
                      className="pcb-footprint-silk"
                      data-part-id={stroke.partId || undefined}
                      data-side={stroke.side}
                      points={stroke.points.map(([x, y]) => `${x},${y}`).join(' ')}
                      fill="none"
                      stroke={palette ? ink(palette,stroke.side,stroke.partId) : stroke.side === 'back' ? layerColor('silkscreen_back') : layerColor('silkscreen')}
                      strokeWidth={stroke.width}
                      strokeLinecap="round"
                      strokeLinejoin="round"
                      opacity={0.9 * fade(stroke.side === 'back' ? 'silkscreen_back' : 'silkscreen')}
                    />
                  ))}

                {authoredSilk.filter(item => controller.visibleLayers.has(item.layer)).map(item => (
                  <path key={`authored-silk-${item.id}`} d={traceCommand(item)} fill="none"
                    stroke={palette ? ink(palette,item.layer==='silkscreen_back'?'back':'front',item.id) : layerColor(item.layer)} strokeWidth={item.width} strokeLinecap="round"
                    data-graphic-id={item.id} opacity={fade(item.layer)}
                    data-selected={isItemSelected('drawing', item.id) || undefined}
                    className={isItemSelected('drawing', item.id) ? 'pcb-segment-selected pcb-graphic-selected' : undefined} />
                ))}

    </>
  // eslint-disable-next-line react-hooks/exhaustive-deps
  ), [
    palette, focusLayer, viaArt, controller.selected, controller.selectedItems, controller.parts, controller.texts,
    controller.silkRenderLive, controller.visibleLayers, controller.getPartFootprintGeometry,
    controller.partSides, authoredSilk, authoredSilkIds, hiddenPartKeys,
  ]);

  return { pours, glPours, glPads, glTracks, glVias, components, boardBelowHandles, boardAboveHandles, pourEntryMarks, pin1Marks, silkWithText };
}

// Keep unchanged lands mounted while adjacent tiles enter or leave the viewport.
const ViaArtwork = memo(function ViaArtwork({ via, viaSelected, opacity, showLabel, gpu, target }: {
  target: boolean;
  gpu: boolean;
  via: BoardView['shownVias'][number];
  viaSelected: boolean;
  opacity: number;
  showLabel: boolean;
}) {
  // KiCad-style via: a filled copper annular ring with a drilled hole.
  const outerRadius = Math.max(1.5, (via.diameter ?? 12) / 2);
  const holeRadius = Math.max(0.6, Math.min(outerRadius - 0.8, (via.drill ?? 5) / 2));
  // A via label is metadata returned by the server board.
  // Do not infer a net from nearby client-side copper.
  const viaNet = via.netName;
  const kind = viaDisplayKind(via);
  const [startLayer, endLayer] = viaLayerSpan(via);
  const language = useLanguage();
  const title = <title>{`${viaKindLabel(kind, language)}${layerLabel(startLayer)}–${layerLabel(endLayer)}${viaNet ? ` · ${viaNet}` : ''}`}</title>;
  const label = viaNet && showLabel ? (
    <text x={via.x + outerRadius + 0.8} y={via.y - outerRadius - 0.8}
      className="pcb-via-label" fontSize={3.5} opacity={gpu && opacity < 1 ? opacity : undefined}>{viaNet}</text>
  ) : null;
  if (gpu) return <>
    {target && <circle data-via-id={via.id} cx={via.x} cy={via.y} r={outerRadius} fill="transparent">{title}</circle>}
    {label}
  </>;
  const halves = kind === 'through' ? null : viaHalfPaths(via.x, via.y, outerRadius);
  return (
    <g
      data-via-id={via.id}
      data-selected={viaSelected || undefined}
      className={viaSelected ? 'pcb-segment-selected pcb-via-selected' : undefined}
      opacity={opacity < 1 ? opacity : undefined}
    >
      {title}
      {halves ? (
        // Blind, buried and micro vias: the land is split in
        // the colours of the first and last layer joined, and
        // outlined in the kind's colour.
        <>
          <path d={halves.left} fill={layerColor(startLayer)} className="pcb-via-land" />
          <path d={halves.right} fill={layerColor(endLayer)} className="pcb-via-land" />
          <circle
            cx={via.x}
            cy={via.y}
            r={outerRadius}
            fill="none"
            stroke={viaKindColor(kind)}
            strokeWidth={Math.max(0.25, outerRadius * 0.22)}
            className="pcb-via-land"
          />
        </>
      ) : (
        <circle cx={via.x} cy={via.y} r={outerRadius} className="pcb-via-ring" />
      )}
      <circle cx={via.x} cy={via.y} r={holeRadius} className="pcb-via-hole" />
      {label}
    </g>
  );
});
