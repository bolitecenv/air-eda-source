import { describe, it, expect } from 'vitest';
import {
  bridgePackage,
  convertBoard,
  type PrintModel,
  type ProjectSnapshot,
  type Registration,
  type ResolvedPad,
} from './easyedaColor';
import { standardInk } from './colorSilk';

function fixture() {
  const profile: Registration['profile'] = [
    [100, 20],
    [300, 20],
    [300, 110],
    [190, 150],
    [100, 150],
  ];
  const reg: Registration = { profile, origin: [50, 200], revision: '123', issues: [], problems: [] };
  const project: ProjectSnapshot = {
    board: {
      layer_count: 2,
      color_silk: { ...standardInk, mask: 'white', outer_oz: 1, finish: 'enig' },
      outline: { kind: 'polygon', vertices: profile.map((point) => ({ point, corner: { kind: 'sharp' } })) },
      parts: [
        {
          refdes: 'R8',
          id: 'p',
          component_id: 'r',
          x: 120,
          y: 50,
          layer: 'back',
          flipped: true,
          rotation: 0,
          footprint_ref: 'chip',
        },
      ],
      traces: [
        { id: 'one', layer: 'back_copper', width: 2, net_name: 'SIG', x1: 150, y1: 70, x2: 260, y2: 60 },
      ],
    },
    library: { footprints: { chip: { pads: [{ pin: '1' }] } } },
  };
  const pads: ResolvedPad[] = [
    {
      component_id: 'r',
      component_path: null,
      refdes: 'R8',
      pin: '1',
      w: 10,
      h: 16,
      x: 150,
      y: 70,
      net: 'SIG',
      side: 'back',
      plated: false,
      shape: 'rect',
    },
  ];
  const model: PrintModel = {
    mask: [
      { side: 'front', openings: [] },
      { side: 'back', openings: [{ kind: 'rect', x: 144, y: 61, w: 12, h: 18 }] },
    ],
    silk: [],
    pours: [],
    copper_graphics: [],
  };
  return { project, reg, pads, model, convert: () => convertBoard(project, pads, model, reg) };
}
describe('EasyEDA Pro color transfer', () => {
  it('uses the registered origin, shape, net and side rather than coupon dimensions', () => {
    const { data, bounds } = fixture().convert();
    expect(bounds).toEqual([100, 20, 200, 130]);
    expect(data.outline.slice(0, 3)).toEqual([196.8503937, 708.6614173, 'L']);
    expect(data.outline.slice(-2)).toEqual(data.outline.slice(0, 2));
    expect(data.image).toEqual([196.8503937, 708.6614173, 787.4015748, 511.8110236]);
    expect(data.lines[0].slice(0, 4)).toEqual(['SIG', 2, 393.7007874, 511.8110236]);
    expect(data.holes[0].slice(0, 4)).toEqual([2, 'R8.1', 393.7007874, 511.8110236]);
    expect(data.holes[0][7]).toBeNull();
    expect(data.holes[0][14]).toEqual({ bottomSolderMask: 3.9370079 });
  });
  it('stops on missing pad data or a misplaced mask window', () => {
    const f = fixture();
    f.pads[0].x++;
    expect(f.convert).toThrow('bridge.mask');
    f.pads.length = 0;
    expect(f.convert).toThrow('bridge.pads');
  });
  it('does not silently flatten arcs or discard layers, vias and pours', () => {
    const {
      project: { board },
      model,
      convert,
    } = fixture();
    board.layer_count = 8;
    expect(convert).toThrow('bridge.layers');
    board.layer_count = 2;
    model.pours.push({});
    expect(convert).toThrow('bridge.zones');
    model.pours = [];
    board.vias = [
      {
        id: 'v',
        x: 120,
        y: 65,
        diameter: 5,
        drill: 2,
        stack: { kind: 'micro', start_layer: 'front_copper', end_layer: 'in1_copper' },
      },
    ];
    expect(convert).toThrow('bridge.vias');
    board.vias = [];
    board.traces![0].bulge = Infinity;
    expect(convert).toThrow('bridge.tracks');
  });
  it('maps a native clockwise arc, a tented barrel and a plane to distinct inner layers', () => {
    const {
      project: { board },
      model,
      reg,
      convert,
    } = fixture();
    board.layer_count = 4;
    const t = board.traces![0];
    t.layer = 'in1_copper';
    t.bulge = Math.tan(Math.PI / 8);
    board.vias = [{ id: 'v', net_name: 'SIG', x: t.x1, y: t.y1, diameter: 8, drill: 4 }];
    board.zones = [{ id: 'plane', net_name: 'GND', layer: 'in2_copper', outline: reg.profile }];
    model.pours = [{}];
    expect(convert).toThrow('bridge.zones');
    reg.copper_polygons_01um = [
      {
        id: 'plane',
        layer: 'in2_copper',
        net: 'GND',
        polygons: [
          [
            [50800, 76200],
            [101600, 76200],
            [101600, 25400],
          ],
        ],
      },
    ];
    const { data } = convert();
    expect(data.layers).toBe(4);
    expect(data.lines).toEqual([]);
    expect(data.arcs[0][1]).toBe(15);
    expect(data.arcs[0][6]).toBeCloseTo(-90);
    expect(data.vias[0]).toEqual(['SIG', 393.7007874, 511.8110236, 15.7480315, 31.496063]);
    expect(data.fills).toEqual([[16, 'GND', [200, 300, 'L', 400, 300, 400, 100, 200, 300]]]);
    t.bulge = -t.bulge;
    expect(convert().data.arcs[0][6]).toBeCloseTo(90);
    reg.copper_polygons_01um[0].net = 'OTHER';
    expect(convert).toThrow('bridge.zones');
  });
  it('requires a clean registration and explicit physical pad geometry', () => {
    const f = fixture();
    f.reg.problems.push('mask');
    expect(f.convert).toThrow('bridge.rules');
    f.reg.problems = [];
    f.pads[0].plated = true;
    expect(f.convert).toThrow('bridge.pads');
  });
});

it('transfers blind, buried and micro vias with layer-specific lands and process metadata', () => {
  const {
    project: { board },
    convert,
  } = fixture();
  board.layer_count = 4;
  board.vias = [
    {
      id: 'a',
      x: 150,
      y: 70,
      diameter: 2.5,
      drill: 1,
      stack: {
        kind: 'micro',
        start_layer: 'front_copper',
        end_layer: 'in1_copper',
        filling: true,
        capping: true,
        layer_diameters: { in1_copper: 3 },
      },
    },
    {
      id: 'b',
      x: 170,
      y: 70,
      diameter: 5,
      drill: 2,
      stack: { kind: 'buried', start_layer: 'in1_copper', end_layer: 'in2_copper' },
    },
    {
      id: 'c',
      x: 190,
      y: 70,
      diameter: 5,
      drill: 2,
      stack: { kind: 'blind', start_layer: 'in2_copper', end_layer: 'back_copper' },
    },
  ];
  const { data } = convert();
  expect(data.spans.map((s) => [s.startLayer, s.endLayer])).toEqual([
    [1, 15],
    [15, 16],
    [16, 2],
  ]);
  expect(data.vias.map((v) => v.slice(5))).toEqual([
    [1, '1-2'],
    [1, '2-3'],
    [1, '3-4'],
  ]);
  expect(data.fills).toEqual([
    [
      15,
      '',
      [399.6062992, 511.8110236, 'ARC', 180, 387.7952756, 511.8110236, 'ARC', 180, 399.6062992, 511.8110236],
    ],
  ]);
  expect(data.limits).toEqual(['bridge.filled']);
  expect(data.processes[0]).toMatchObject({
    span: '1-2',
    drill_mm: 0.1,
    lands_mm: [0.25, 0.3],
    filling: true,
    capping: true,
  });
  board.vias[0].stack!.end_layer = 'in2_copper';
  expect(convert).toThrow('bridge.vias');
});

it('separates rotated back pad expansion from extra front and back openings', () => {
  const {
    project: { board },
    model,
    pads,
    convert,
  } = fixture();
  pads[0].angle = 30;
  const points: [number, number][] = [
    [-6, -9],
    [6, -9],
    [6, 9],
    [-6, 9],
  ].map(([u, v]) => [150 + u * Math.cos(Math.PI / 6) - v / 2, 70 + u / 2 + v * Math.cos(Math.PI / 6)]);
  model.mask[1].openings = [{ kind: 'polygon', points }];
  board.mask_graphics = model.mask.map((m) => {
    const path: [number, number][] = [
      [110, 40],
      [120, 40],
      [120, 50],
    ];
    m.openings.push({ kind: 'polygon', points: path });
    return { id: m.side, side: m.side, width: 0, filled: true, points: path };
  });
  const { data } = convert();
  expect(data.holes[0][4]).toBe(-30);
  expect(data.holes[0][14]).toEqual({ bottomSolderMask: 3.9370079 });
  expect(data.fills.map((f) => f[0])).toEqual([5, 6]);
  model.mask[1].openings.pop();
  expect(convert).toThrow('bridge.mask');
});

describe('review-only color exports', () => {
  const layerError = { code: 'BOARD_COLOR_SILK', severity: 'error', message: 'Color silkscreen: layers' };
  const images = ['data:image/png;base64,AAAA', 'data:image/png;base64,AAAA'];
  it.each([6, 8, 10, 12, 14, 16, 18, 20])(
    'maps all copper layers for %i layers without clearing the release error',
    (layers) => {
      const {
        project: { board },
        reg,
        convert,
      } = fixture();
      board.layer_count = layers;
      Object.assign(reg, { layers, problems: ['layers'], issues: [layerError] });
      board.traces![0].layer = 'in' + (layers - 2) + '_copper';
      board.vias = [
        {
          id: 'b',
          x: 150,
          y: 70,
          diameter: 5,
          drill: 2,
          stack: { kind: 'buried', start_layer: 'in1_copper', end_layer: board.traces![0].layer },
        },
      ];
      const { data } = convert();
      expect(data.lines[0][1]).toBe(12 + layers);
      expect(data.spans).toEqual([{ name: '2-' + (layers - 1), startLayer: 15, endLayer: 12 + layers }]);
      expect(bridgePackage(data, images, '123').name).toBe('AIR-Preview-123');
      expect(reg.issues).toEqual([layerError]);
      reg.issues.push({ code: 'BOARD_OTHER' });
      expect(convert).toThrow('bridge.rules');
      reg.issues = [{ ...layerError, message: 'Color silkscreen: mask' }];
      expect(convert).toThrow('bridge.rules');
      reg.issues = [layerError];
      board.traces![0].layer = 'in' + (layers - 1) + '_copper';
      expect(convert).toThrow('bridge.layers');
    },
  );
  it('marks a board-level process plan for review without modifying it', () => {
    const { project, convert } = fixture();
    expect(convert().data.limits).toEqual([]);
    project.design_rules = { via_in_pad_plan: 'epoxy_filled_capped' };
    const bundle = bridgePackage(convert().data, images, '321');
    expect(bundle.name).toBe('AIR-Preview-321');
    expect(JSON.parse(bundle.process!)).toMatchObject({
      release_eligible: false,
      via_in_pad_plan: 'epoxy_filled_capped',
      review_reasons: ['bridge.filled'],
    });
  });
});
