import type { BoardDto } from './boardDtos';
import type { BoardPadDto } from './useBoardPads';
import type { RenderMask, RenderSilk } from './types';
import { filesZip } from '../common/downloadFiles';
import runtime from './easyeda-runtime.mjs?raw';

type Point = [number, number];
type Land = {
  pin: string;
  plated_through?: boolean;
  hole_shape?: string;
  hole_diameter?: number;
  hole_width?: number;
  hole_height?: number;
};
export type ProjectSnapshot = {
  board: BoardDto & { copper_graphics?: unknown[]; paste_inset_um?: Record<string, number> };
  library: { footprints: Record<string, { pads: Land[] }> };
};
export type ResolvedPad = BoardPadDto & { shape: string };
export type PrintModel = {
  mask: RenderMask[];
  silk: (Omit<RenderSilk, 'partId'> & { part_id?: string })[];
  copper_graphics: unknown[];
  pours: unknown[];
};
export type Registration = {
  copper_polygons_01um?: { id: string; layer: string; net: string; polygons: Point[][] }[] | null;
  profile: Point[];
  origin: Point;
  revision: string;
  problems: string[];
  issues: unknown[];
};
function requireFeature(ok: unknown, key: string): asserts ok {
  if (!ok) throw Error('bridge.' + key);
}
const mil = (v: number) => {
  requireFeature(Number.isFinite(v), 'geometry');
  return Number((v / 0.254).toFixed(7));
};
const near = (a: number, b: number) => Math.abs(a - b) < 1e-5;

export function convertBoard(
  { board: b, library }: ProjectSnapshot,
  pads: ResolvedPad[],
  model: PrintModel,
  reg: Registration,
) {
  requireFeature(b.layer_count === 2 || b.layer_count === 4, 'layers');
  requireFeature(b.color_silk && !reg.problems.length && !reg.issues.length, 'rules');
  const layerId = (layer: string) => {
    if (layer === 'front_copper') return 1;
    if (layer === 'back_copper') return 2;
    if (b.layer_count === 4 && layer === 'in1_copper') return 15;
    if (b.layer_count === 4 && layer === 'in2_copper') return 16;
    throw Error('bridge.layers');
  };
  const zones = b.zones ?? [];
  const copper = reg.copper_polygons_01um ?? [];
  requireFeature(
    copper.length === zones.length &&
      model.pours.length === zones.length &&
      (!b.imported_zone_fills || zones.length > 0),
    'zones',
  );
  const seen = new Set<string>();
  const fills = copper.flatMap(({ id, layer, net, polygons }) => {
    requireFeature(
      !seen.has(id) &&
        zones.some((z) => z.id === id && z.layer === layer && z.net_name === net) &&
        polygons.length,
      'zones',
    );
    seen.add(id);
    return polygons.map((points) => {
      requireFeature(
        points.length >= 3 && points.every((p) => p.length === 2 && p.every(Number.isSafeInteger)),
        'zones',
      );
      // Manufacturing grid already includes the origin and upward Y, 1000 ticks per canvas unit.
      const path = points.map(([x, y]) => [mil(x / 1000), mil(y / 1000)]);
      return [layerId(layer), net, [...path[0], 'L', ...path.slice(1).flat(), ...path[0]]];
    });
  });
  requireFeature(
    !b.mask_graphics?.length &&
      !model.copper_graphics.length &&
      !b.copper_graphics?.length &&
      !Object.keys(b.paste_inset_um ?? {}).length &&
      !b.texts?.some((t) => !t.hidden && !t.layer.includes('silkscreen')),
    'graphics',
  );
  const {
    profile,
    origin: [ox, oy],
  } = reg;
  requireFeature(
    b.outline?.kind === 'polygon' &&
      b.outline.vertices.every((v) => v.corner.kind === 'sharp') &&
      profile.length >= 3,
    'outline',
  );
  const [x, y, r, bottom] = profile.reduce(
    ([l, t, r, b], [u, v]) => [Math.min(l, u), Math.min(t, v), Math.max(r, u), Math.max(b, v)],
    [Infinity, Infinity, -Infinity, -Infinity],
  );
  const bounds = [x, y, r - x, bottom - y];
  requireFeature(r > x && bottom > y, 'outline');
  const xy = (x: number, y: number) => [mil(x - ox), mil(oy - y)];
  const first = xy(...profile[0]);
  const outline = [...first, 'L', ...profile.slice(1).flatMap((p) => xy(...p)), ...first];
  const image = [...xy(x, y), mil(r - x), mil(bottom - y)];
  const vias = (b.vias ?? []).map((v) => {
    const s = v.stack;
    requireFeature(
      !s ||
        (s.kind === 'through' &&
          s.start_layer === 'front_copper' &&
          s.end_layer === 'back_copper' &&
          !s.filling &&
          !s.capping &&
          !Object.keys(s.layer_diameters ?? {}).length),
      'vias',
    );
    requireFeature(v.drill > 0 && v.diameter > v.drill, 'vias');
    return [v.net_name ?? '', ...xy(v.x, v.y), mil(v.drill), mil(v.diameter)];
  });
  const lines = [],
    arcs = [];
  for (const t of b.traces ?? []) {
    if (['silkscreen', 'silkscreen_back', 'front_silkscreen', 'back_silkscreen'].includes(t.layer)) continue;
    requireFeature(t.width > 0 && (t.x1 !== t.x2 || t.y1 !== t.y2), 'tracks');
    const args = [t.net_name ?? '', layerId(t.layer), ...xy(t.x1, t.y1), ...xy(t.x2, t.y2)];
    if (t.bulge) {
      const sweep = (-720 * Math.atan(t.bulge)) / Math.PI;
      requireFeature(Number.isFinite(sweep) && Math.abs(sweep) < 360, 'tracks');
      arcs.push([...args, sweep, mil(t.width)]);
    } else lines.push([...args, mil(t.width)]);
  }
  // Match each actual solder mask window exactly once, including per-part growth.
  const windows = model.mask.flatMap((m) => m.openings.map((o) => ({ side: m.side, o })));
  requireFeature(
    ['front', 'back'].every((s) => model.mask.filter((m) => m.side === s).length === 1),
    'mask',
  );
  const parts = new Map((b.parts ?? []).map((p) => [p.refdes, p]));
  requireFeature(parts.size === (b.parts ?? []).length, 'pads');
  const remaining = new Map<string, Land>();
  for (const [ref, p] of parts) {
    const defs = library?.footprints?.[p.footprint_ref]?.pads;
    requireFeature(defs?.length, 'pads');
    for (const d of defs) {
      const key = JSON.stringify([ref, d.pin]);
      requireFeature(!remaining.has(key), 'pads');
      remaining.set(key, d);
    }
  }
  const holes = pads.map((p) => {
    const key = JSON.stringify([p.refdes, p.pin]),
      d = remaining.get(key);
    requireFeature(
      d &&
        parts.get(p.refdes)?.component_id === p.component_id &&
        !!d.plated_through === p.plated &&
        (p.side === 'front' || p.side === 'back') &&
        p.w > 0 &&
        p.h > 0 &&
        (p.angle ?? 0) % 180 === 0,
      'pads',
    );
    remaining.delete(key);
    const rect = p.shape === 'rect';
    requireFeature(rect || (['circle', 'oval'].includes(p.shape) && near(p.w, p.h)), 'pads');
    const drill = d.hole_diameter ?? 0;
    requireFeature(
      p.plated
        ? d.hole_shape === 'circle' &&
            drill > 0 &&
            drill < Math.min(p.w, p.h) &&
            near(d.hole_width ?? drill, drill) &&
            near(d.hole_height ?? drill, drill)
        : !drill && !d.hole_width && !d.hole_height,
      'pads',
    );
    const expansion: Record<string, number> = {};
    for (const side of p.plated ? ['front', 'back'] : [p.side]) {
      const i = windows.findIndex(
        ({ side: s, o }) =>
          s === side &&
          (rect
            ? o.kind === 'rect' &&
              near(o.x + o.w / 2, p.x) &&
              near(o.y + o.h / 2, p.y) &&
              near(o.w - p.w, o.h - p.h)
            : o.kind === 'disc' && near(o.x, p.x) && near(o.y, p.y)),
      );
      requireFeature(i >= 0, 'mask');
      const { o } = windows.splice(i, 1)[0];
      const growth = o.kind === 'disc' ? o.r - p.w / 2 : o.kind === 'rect' ? (o.w - p.w) / 2 : NaN;
      requireFeature(growth >= -1e-5, 'mask');
      expansion[side === 'front' ? 'topSolderMask' : 'bottomSolderMask'] = mil(Math.max(0, growth));
    }
    return [
      p.plated ? 12 : p.side === 'front' ? 1 : 2,
      p.refdes + '.' + p.pin,
      ...xy(p.x, p.y),
      0,
      rect ? ['RECT', mil(p.w), mil(p.h), 0] : ['ELLIPSE', mil(p.w), mil(p.h)],
      p.net ?? '',
      p.plated ? ['ROUND', mil(drill)] : null,
      0,
      0,
      0,
      p.plated,
      0,
      null,
      expansion,
    ];
  });
  requireFeature(!remaining.size, 'pads');
  requireFeature(!windows.length, 'mask');
  return { bounds, data: { layers: b.layer_count, holes, lines, arcs, vias, fills, outline, image } };
}

// Package only primitives and final flattened plates. Never include project source or credentials.
export function bridgePackage(
  data: ReturnType<typeof convertBoard>['data'],
  images: string[],
  revision: string,
) {
  requireFeature(
    images.length === 2 && images.every((i) => /^data:image\/png;base64,[A-Za-z0-9+/]+=*$/.test(i)),
    'geometry',
  );
  requireFeature(/^\d+$/.test(revision), 'geometry');
  const suffix = revision.slice(-8);
  const name = 'AIR-Color-' + suffix;
  const uuid = Array.from(crypto.getRandomValues(new Uint8Array(16)), (v) =>
    v.toString(16).padStart(2, '0'),
  ).join('');
  const manifest = {
    name: name.toLowerCase(),
    uuid,
    displayName: name,
    description: 'Create a new PCB and export color Gerber',
    version: '1.0.0',
    publisher: 'AIR-EDA',
    engines: { eda: '^4.1.0' },
    categories: 'Other',
    activationEvents: {},
    entry: './dist/index',
    dependentExtensions: {},
    headerMenus: {
      pcb: [
        {
          id: 'air' + suffix,
          title: name,
          menuItems: [
            { id: 'export' + suffix, title: 'Create PCB and export color Gerber', registerFn: 'create' },
          ],
        },
      ],
    },
  };
  const source = `var edaEsbuildExportName = (() => {
 ${runtime.replace('export async function createCoupon', 'async function createCoupon')}
 return {activate(){}, async create(){
 try {await createCoupon(eda,${JSON.stringify(data)},${JSON.stringify(images)},'${name}');}
 catch(error){eda.sys_Dialog.showInformationMessage(String(error),'${name}');}
 }};
 })();`;
  return filesZip({ 'extension.json': JSON.stringify(manifest), 'dist/index.js': source });
}
