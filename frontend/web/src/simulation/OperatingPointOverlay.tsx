import { useLabel } from '../common/labels';
import { formatSi } from './simulationModel';
import type { SchematicRenderRoute } from '../schematic/schematicRenderTypes';

/// A drawn net label (on a pin or free-standing): where a net that has no
/// wire on this sheet is still visible.
export type NetLabelAnchor = { net: string; x: number; y: number; anchor?: 'start' | 'end' };

type Props = {
  netRoutes: SchematicRenderRoute[];
  labels: NetLabelAnchor[];
  /// Net name → volts, from an operating-point result.
  voltages: Record<string, number>;
  stale: boolean;
};

/// One voltage tag per net on the sheet, at the label anchor of the net's
/// longest drawn wire, or above its first net label when the net is carried
/// by labels alone. Only meaningful on the top sheet: child-module local net
/// names are not the global net names the simulation reports, so the
/// workspace does not mount this inside a module.
export function OperatingPointOverlay({ netRoutes, labels, voltages, stale }: Props) {
  const labelText = useLabel();
  const anchors = new Map<string, { x: number; y: number; length: number }>();
  for (const { line, route } of netRoutes) {
    if (!line.name || !(line.name in voltages)) continue;
    const length = route.points.reduce((sum, point, index) => (
      index === 0 ? 0 : sum + Math.abs(point.x - route.points[index - 1].x) + Math.abs(point.y - route.points[index - 1].y)
    ), 0);
    const best = anchors.get(line.name);
    if (!best || length > best.length) anchors.set(line.name, { x: route.labelX, y: route.labelY, length });
  }
  for (const label of labels) {
    if (anchors.has(label.net) || !(label.net in voltages)) continue;
    // Label text runs away from its pin; centre the tag over the text.
    const shift = label.anchor === 'end' ? -18 : label.anchor === 'start' ? 18 : 0;
    anchors.set(label.net, { x: label.x + shift, y: label.y - 4, length: 0 });
  }
  return (
    <g className={`sim-op-overlay ${stale ? 'sim-op-overlay-stale' : ''}`} pointerEvents="none" aria-label={labelText('operatingPointVoltage')}>
      {[...anchors.entries()].map(([net, { x, y }]) => {
        const text = formatSi(voltages[net], 'V', 3);
        const width = text.length * 6.4 + 10;
        return (
          <g key={net} transform={`translate(${x}, ${y - 16})`}>
            <rect x={-width / 2} y={-9} width={width} height={16} rx={3} />
            <text textAnchor="middle" dominantBaseline="middle" y={0}>{text}</text>
          </g>
        );
      })}
    </g>
  );
}
