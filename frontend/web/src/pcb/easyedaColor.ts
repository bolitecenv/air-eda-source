import { copperStackup } from './types';
import { colorTransferLimits, isColorLayerIssue } from './colorSilk';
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
  design_rules?: Pick<import('./usePcbDesignRules').DesignRulesConfig, 'via_in_pad_plan'>;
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
  layers?: number;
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
  { board: b, library, design_rules }: ProjectSnapshot,
  pads: ResolvedPad[],
  model: PrintModel,
  reg: Registration,
) {
  const layers = b.layer_count;
  requireFeature(
    layers !== undefined && Number.isInteger(layers) && layers >= 2 && layers <= 20 && layers % 2 === 0,
    'layers',
  );
  const stack: string[] = copperStackup(layers);
  const viaPlan = design_rules?.via_in_pad_plan ?? 'unspecified';
  const limits = colorTransferLimits(layers, b.vias ?? [], viaPlan);
  const previewLayers =
    layers > 4 && reg.layers === layers && reg.problems.length === 1 && reg.problems[0] === 'layers';
  requireFeature(
    (reg.layers === undefined || reg.layers === layers) && (layers <= 4 || previewLayers),
    'layers',
  );
  requireFeature(
    b.color_silk &&
      (previewLayers
        ? reg.issues.length === 1 && isColorLayerIssue(reg.issues[0])
        : !reg.problems.length && !reg.issues.length),
    'rules',
  );
  const layerId = (layer: string) => {
    const index = stack.indexOf(layer);
    requireFeature(index >= 0, 'layers');
    return index === 0 ? 1 : index === layers - 1 ? 2 : 14 + index;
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
    !model.copper_graphics.length &&
      !b.copper_graphics?.length &&
      !Object.keys(b.paste_inset_um ?? {}).length &&
      !b.texts?.some(
        (t) => !t.hidden && !t.layer.includes('silkscreen') && !['front_mask', 'back_mask'].includes(t.layer),
      ),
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
  const spans = new Map<string, { name: string; startLayer: number; endLayer: number }>();
  const processes = [];
  const vias = [];
  for (const v of b.vias ?? []) {
    const s = v.stack;
    const a = s ? stack.indexOf(s.start_layer) : 0,
      z = s ? stack.indexOf(s.end_layer) : stack.length - 1;
    const through = a === 0 && z === stack.length - 1;
    const kind = s?.kind ?? 'through';
    requireFeature(
      a >= 0 &&
        a < z &&
        (kind === 'through'
          ? through
          : kind === 'buried'
            ? a > 0 && z < stack.length - 1
            : (kind === 'micro' || kind === 'blind') &&
              !through &&
              (a === 0 || z === stack.length - 1) &&
              (kind !== 'micro' || z === a + 1)),
      'vias',
    );
    const span = stack.slice(a, z + 1);
    requireFeature(
      Object.keys(s?.layer_diameters ?? {}).every((l) => span.includes(l)),
      'vias',
    );
    const lands = span.map((l) => s?.layer_diameters?.[l] ?? v.diameter);
    const diameter = Math.min(...lands);
    requireFeature(v.drill > 0 && diameter > v.drill, 'vias');
    const args = [v.net_name ?? '', ...xy(v.x, v.y), mil(v.drill), mil(diameter)];
    const name = a + 1 + '-' + (z + 1);
    if (!through) {
      spans.set(name, { name, startLayer: layerId(stack[a]), endLayer: layerId(stack[z]) });
      args.push(1, name);
    }
    vias.push(args);
    // Use the smallest barrel land and add copper only on enlarged layers.
    lands.forEach((d, i) => {
      if (d <= diameter) return;
      // A CIRCLE fill adds a 0.2 mil stroke in EasyEDA Pro 4.1.128.
      // A closed two-arc contour keeps the requested diameter.
      const right = xy(v.x + d / 2, v.y),
        left = xy(v.x - d / 2, v.y);
      fills.push([layerId(span[i]), v.net_name ?? '', [...right, 'ARC', 180, ...left, 'ARC', 180, ...right]]);
    });
    if (!through || s?.filling || s?.capping || s?.layer_diameters)
      processes.push({
        id: v.id,
        kind,
        span: name,
        x_mm: (v.x - ox) / 10,
        y_mm: (oy - v.y) / 10,
        drill_mm: v.drill / 10,
        lands_mm: lands.map((d) => d / 10),
        filling: s?.filling ?? null,
        capping: s?.capping ?? null,
      });
  }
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
  // build_project_mask appends graphic and text contours after pad windows.
  const padCount = (side: string) => pads.filter((p) => p.plated || p.side === side).length;
  const windows = model.mask.flatMap((m) =>
    m.openings.slice(0, padCount(m.side)).map((o) => ({ side: m.side, o })),
  );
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
        Number.isFinite(p.angle ?? 0),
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
      const angle = ((p.angle ?? 0) * Math.PI) / 180;
      const cos = Math.cos(angle),
        sin = Math.sin(angle);
      let growth = NaN;
      const i = windows.findIndex(({ side: s, o }) => {
        if (s !== side) return false;
        if (o.kind === 'polygon') {
          if (!o.points.length) return false;
          // Transform mask vertices into the pad's own axes, including back-side rotations.
          const local = o.points.map(([x, y]) => [
            (x - p.x) * cos + (y - p.y) * sin,
            (y - p.y) * cos - (x - p.x) * sin,
          ]);
          const [u, v] = local[0];
          growth = rect ? Math.abs(u) - p.w / 2 : Math.hypot(u, v) - p.w / 2;
          if (rect) {
            const keys = new Set(local.map(([a, b]) => Math.sign(a) + ',' + Math.sign(b)));
            return (
              local.length === 4 &&
              keys.size === 4 &&
              local.every(
                ([a, b]) => near(Math.abs(a), p.w / 2 + growth) && near(Math.abs(b), p.h / 2 + growth),
              )
            );
          }
          return local.length >= 8 && local.every(([a, b]) => near(Math.hypot(a, b), p.w / 2 + growth));
        }
        if (o.kind === 'rect') {
          growth = (o.w - p.w) / 2;
          return (
            rect &&
            near(sin, 0) &&
            near(o.x + o.w / 2, p.x) &&
            near(o.y + o.h / 2, p.y) &&
            near(o.h - p.h, 2 * growth)
          );
        }
        growth = o.r - p.w / 2;
        return !rect && near(o.x, p.x) && near(o.y, p.y);
      });
      requireFeature(i >= 0 && growth >= -1e-5, 'mask');
      windows.splice(i, 1);
      expansion[side === 'front' ? 'topSolderMask' : 'bottomSolderMask'] = mil(Math.max(0, growth));
    }
    return [
      p.plated ? 12 : p.side === 'front' ? 1 : 2,
      p.refdes + '.' + p.pin,
      ...xy(p.x, p.y),
      -(p.angle ?? 0),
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
  // The render model has already transformed part-local shapes to their physical face.
  const graphics = b.mask_graphics ?? [];
  const maskText = b.texts?.some((t) => !t.hidden && t.layer.endsWith('_mask'));
  const required = [0, 0];
  for (const g of graphics) {
    const owner = b.parts?.find((p) => p.id === g.owner_part_id);
    requireFeature(
      (!g.owner_part_id || owner) &&
        ['front', 'back'].includes(g.side) &&
        g.points.length >= (g.filled ? 3 : 2) &&
        (g.filled || g.width > 0),
      'mask',
    );
    const back = (g.side === 'back') !== !!(owner?.flipped || owner?.layer === 'back');
    required[Number(back)] += Number(g.filled) + (g.width > 0 ? g.points.length - 1 : 0);
  }
  for (const [i, side] of ['front', 'back'].entries()) {
    const extra = model.mask.find((m) => m.side === side)!.openings.slice(padCount(side));
    requireFeature(maskText ? extra.length >= required[i] : extra.length === required[i], 'mask');
    for (const o of extra) {
      requireFeature(o.kind === 'polygon' && o.points.length >= 3, 'mask');
      const points = o.points.map((p) => xy(...p));
      fills.push([5 + i, '', [...points[0], 'L', ...points.slice(1).flat(), ...points[0]]]);
    }
  }

  return {
    bounds,
    data: {
      layers,
      limits,
      viaPlan,
      holes,
      lines,
      arcs,
      vias,
      spans: [...spans.values()],
      processes,
      fills,
      outline,
      image,
    },
  };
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
  const name = (data.limits.length ? 'AIR-Preview-' : 'AIR-Color-') + suffix;
  const command = data.limits.length
    ? 'Create PCB for review only - do not submit'
    : 'Create PCB and export color Gerber';
  const uuid = Array.from(crypto.getRandomValues(new Uint8Array(16)), (v) =>
    v.toString(16).padStart(2, '0'),
  ).join('');
  const manifest = {
    name: name.toLowerCase(),
    uuid,
    displayName: name,
    description: command,
    version: '1.1.0',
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
          menuItems: [{ id: 'export' + suffix, title: command, registerFn: 'create' }],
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
  const process =
    data.processes.length || data.viaPlan !== 'unspecified'
      ? JSON.stringify(
          {
            revision,
            layers: data.layers,
            release_eligible: false,
            review_reasons: data.limits,
            via_in_pad_plan: data.viaPlan,
            coordinate_system: 'Gerber mm, Y up',
            vias: data.processes,
          },
          null,
          2,
        )
      : null;
  const files: Record<string, string> = {
    'extension.json': JSON.stringify(manifest),
    'dist/index.js': source,
  };
  if (process) files['via-process.json'] = process;
  return { file: filesZip(files), process, name, limits: data.limits };
}
