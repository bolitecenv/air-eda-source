import { describe, expect, it } from 'vitest';
import { boardToPcbState, pcbStateToBoard, type BoardDto } from './boardSync';
import type { PcbLayerId } from './types';

/// `boardSync` is the only translation between the server's Board and the PCB
/// editor's state, and both directions are used on every edit: the editor loads
/// what the server holds, and its debounced write-back sends the whole board
/// back. Anything this layer drops is silently lost from the design, so what it
/// must preserve is pinned here rather than left to be noticed on a board.

function boardWith(overrides: Partial<BoardDto> = {}): BoardDto {
  return {
    parts: [
      {
        id: 'part-c1-0',
        component_id: 'c1',
        component_path: null,
        source_key: 'c1@0',
        refdes: 'R1',
        footprint_ref: 'Resistor_SMD:R_0603_1608Metric',
        x: 100,
        y: 200,
        layer: 'front',
        rotation: 90,
        flipped: false,
      },
    ],
    traces: [
      {
        id: 't1',
        layer: 'front_copper',
        width: 2.4,
        net_name: 'VCC',
        x1: 0,
        y1: 0,
        x2: 10,
        y2: 0,
      },
      {
        id: 'outline-1',
        layer: 'board_outline',
        width: 1,
        net_name: null,
        x1: 0,
        y1: 0,
        x2: 100,
        y2: 0,
      },
    ],
    vias: [{ id: 'v1', x: 5, y: 5, diameter: 6, drill: 3, net_name: 'GND' }],
    net_settings: [{ net_name: 'VCC', trace_width: 4, via_diameter: 8, via_drill: 4 }],
    zones: [
      {
        id: 'z1',
        layer: 'back_copper',
        net_name: 'GND',
        outline: [
          [0, 0],
          [50, 0],
          [50, 50],
        ],
        clearance: 2.5,
        edge_clearance: 3,
        thermal_relief: true,
        spoke_width: 2.5,
      },
    ],
    layer_count: 4,
    ...overrides,
  };
}

describe('boardToPcbState', () => {
  it('splits traces from drawings by whether the layer carries copper', () => {
    const state = boardToPcbState(boardWith());

    expect(state.traces.map((t) => t.id)).toEqual(['t1']);
    expect(state.drawings.map((d) => d.id)).toEqual(['outline-1']);
  });

  it('treats an inner copper layer as copper', () => {
    const board = boardWith({
      traces: [
        { id: 't-in1', layer: 'in1_copper', width: 2, net_name: 'D0', x1: 0, y1: 0, x2: 1, y2: 1 },
      ],
    });

    expect(boardToPcbState(board).traces.map((t) => t.id)).toEqual(['t-in1']);
    expect(boardToPcbState(board).drawings).toEqual([]);
  });

  it('reads a part on the back as flipped', () => {
    const board = boardWith({
      parts: [{ ...boardWith().parts![0], layer: 'back', flipped: false }],
    });

    expect(boardToPcbState(board).parts[0].flipped).toBe(true);
  });

  it('drops a net setting that carries no actual override', () => {
    const board = boardWith({
      net_settings: [
        { net_name: 'VCC', trace_width: 4, via_diameter: null, via_drill: null },
        { net_name: 'GND', trace_width: null, via_diameter: null, via_drill: null },
      ],
    });

    const { netSettings } = boardToPcbState(board);
    expect(netSettings).toEqual({ VCC: { traceWidth: 4 } });
  });

  it('answers with empty collections for a board that has never been saved', () => {
    expect(boardToPcbState(null)).toEqual({
      texts: [],
      parts: [],
      traces: [],
      drawings: [],
      vias: [],
      netSettings: {},
      zones: [],
      unfilledZones: [],
    });
  });

  it('keeps outline-only zones apart, so a board write never fills them', () => {
    const zone = { id: 'z1', layer: 'back_copper', net_name: 'GND', outline: [[0, 0], [10, 0], [10, 10]] as Array<[number, number]>, clearance: 2.5 };
    const state = boardToPcbState({
      zones: [],
      unfilled_zones: [zone],
      zone_drawn_outlines: [{ zone_id: 'z1', outline: [[-5, -5], [15, -5], [15, 15]] }],
    });
    expect(state.zones).toEqual([]);
    expect(state.unfilledZones).toMatchObject([{ id: 'z1', unfilled: true, drawnOutline: [[-5, -5], [15, -5], [15, 15]] }]);
    // The write-back carries only the editor's filled zones.
    expect(pcbStateToBoard({ ...state, zones: state.zones }).zones).toEqual([]);
  });

  describe('source key', () => {
    // The key ties a placement to the schematic occurrence it realizes, and is
    // what `syncPartsFromSchematic` reconciles against. Getting it wrong resets
    // a placed part to the schematic layout instead of leaving it where it was.
    it('uses the key the backend assigned', () => {
      const state = boardToPcbState(boardWith());
      expect(state.parts[0].sourceKey).toBe('c1@0');
    });

    it('falls back to the hierarchical path for a board saved before keys existed', () => {
      const board = boardWith({
        parts: [{ ...boardWith().parts![0], source_key: null, component_path: 'M1/c1' }],
      });
      expect(boardToPcbState(board).parts[0].sourceKey).toBe('M1/c1');
    });

    it('falls back to the first occurrence when there is neither', () => {
      const board = boardWith({
        parts: [{ ...boardWith().parts![0], source_key: null, component_path: null }],
      });
      expect(boardToPcbState(board).parts[0].sourceKey).toBe('c1@0');
    });
  });
});

describe('pcbStateToBoard', () => {
  it('merges traces and drawings back into one trace list', () => {
    const state = boardToPcbState(boardWith());
    const board = pcbStateToBoard({ ...state, layerCount: 4 });

    expect(board.traces?.map((t) => t.id).sort()).toEqual(['outline-1', 't1']);
  });

  it('writes a flipped part onto the back layer', () => {
    const state = boardToPcbState(boardWith());
    state.parts[0].flipped = true;

    expect(pcbStateToBoard({ ...state }).parts?.[0].layer).toBe('back');
  });
});

describe('a board that goes to the server and comes back', () => {
  // The editor autosaves and re-reads continuously, so anything not preserved
  // here degrades a little on every save until it is gone.
  const original = boardWith();
  const roundTripped = pcbStateToBoard({
    ...boardToPcbState(original),
    layerCount: original.layer_count,
  });

  it('keeps the placement of every part', () => {
    expect(roundTripped.parts).toEqual(original.parts);
  });

  it('keeps the source key, so the next schematic sync still recognises the part', () => {
    expect(roundTripped.parts?.[0].source_key).toBe('c1@0');
  });

  it('keeps copper and board drawings alike', () => {
    const byId = (list: typeof original.traces) =>
      [...(list ?? [])].sort((a, b) => a.id.localeCompare(b.id));
    expect(byId(roundTripped.traces)).toEqual(byId(original.traces));
  });

  it('keeps vias, net settings and pours', () => {
    expect(roundTripped.vias).toEqual(original.vias);
    expect(roundTripped.net_settings).toEqual(original.net_settings);
    expect(roundTripped.zones).toEqual(original.zones);
  });

  it('keeps the copper stackup', () => {
    expect(roundTripped.layer_count).toBe(4);
  });

  it('survives being round-tripped twice without drifting', () => {
    const twice = pcbStateToBoard({
      ...boardToPcbState(roundTripped),
      layerCount: roundTripped.layer_count,
    });
    expect(twice).toEqual(roundTripped);
  });
});

describe('an unknown layer name', () => {
  // The server's layer vocabulary can grow; a name the editor does not know
  // must land somewhere drawable rather than crash the canvas.
  it('puts a trace on the front copper', () => {
    const board = boardWith({
      traces: [{ id: 't?', layer: 'mystery', width: 1, net_name: null, x1: 0, y1: 0, x2: 1, y2: 1 }],
    });
    const state = boardToPcbState(board);
    expect(state.traces[0].layer).toBe<PcbLayerId>('front_copper');
  });

  it('puts a pour on the back copper', () => {
    const board = boardWith({
      zones: [{ ...boardWith().zones![0], layer: 'mystery' }],
    });
    expect(boardToPcbState(board).zones[0].layer).toBe<PcbLayerId>('back_copper');
  });
});


describe('authored silkscreen layer round trip', () => {
  it('keeps both legend sides out of electrical copper when the editor saves', () => {
    const board = boardWith({ traces: ['front_silkscreen', 'back_silkscreen'].map((layer,i) => ({
      id: `legend-${i}`, layer, width: 2, x1: 10, y1: 10, x2: 20, y2: 10,
    })) });
    const state = boardToPcbState(board);
    expect(state.traces).toHaveLength(0);
    expect(state.drawings.map(d => d.layer)).toEqual(['silkscreen','silkscreen_back']);
    const restored=pcbStateToBoard(state);
    expect(restored.traces?.map(t=>t.layer)).toEqual(['front_silkscreen','back_silkscreen']);
    expect(restored.traces?.every(t=>t.net_name==null)).toBe(true);
  });

  it('shows a server lock but never writes one back', () => {
    const board = boardWith();
    board.parts![0] = { ...board.parts![0], lock: { reason: 'M3 boss' } };
    const state = boardToPcbState(board);
    expect(state.parts[0]).toMatchObject({ locked: true, lockReason: 'M3 boss' });
    // Only set_part_lock changes a lock; the debounced board write leaves it alone.
    expect(pcbStateToBoard(state).parts?.[0]).not.toHaveProperty('lock');
  });
});


it('round-trips portable text without changing imported vectors or text metadata', () => {
  const text = {
    id: 'pcb-text-roundtrip', text: 'USB-C\n電源', shown_text: 'USB-C\n電源', layer: 'back_silkscreen',
    position: [100,200] as [number,number], rotation: 90, size: [12,12] as [number,number], thickness: 1.5,
    mirrored: true, bold: false, italic: false, hidden: false, horizontal_justify: -1, vertical_justify: -1,
    role: 'user', geometry_engine: 'KiCad fixture',
    strokes: [{width:1.5,points:[[99.5,205.25],[90,205.25]] as Array<[number,number]>}],
  };
  const board = boardWith({texts:[text]});
  expect(pcbStateToBoard(boardToPcbState(board)).texts).toEqual([text]);
  expect(pcbStateToBoard({...boardToPcbState(board),texts:[]}).texts).toEqual([]);
});

describe('layer-span via round trip', () => {
  it('saves a microvia as a microvia, and a plain via without a stack', () => {
    const micro = {
      id: 'mv', x: 1, y: 2, diameter: 2.75, drill: 1, net_name: 'GND',
      stack: { kind: 'micro' as const, start_layer: 'front_copper', end_layer: 'in1_copper', layer_diameters: { in1_copper: 2.55 }, filling: true, capping: true },
    };
    const board = boardWith({ vias: [micro, { id: 'v1', x: 5, y: 5, diameter: 6, drill: 3, net_name: 'GND' }] });
    const saved = pcbStateToBoard(boardToPcbState(board)).vias ?? [];
    expect(saved[0]).toEqual(micro);
    expect(saved[1]).not.toHaveProperty('stack');
    // Moving the via in the editor keeps its span.
    const state = boardToPcbState(board);
    state.vias[0] = { ...state.vias[0]!, x: 9 };
    expect(pcbStateToBoard(state).vias?.[0]?.stack).toEqual(micro.stack);
  });
});

it('round-trips a signed copper arc without splitting it', () => {
  const arc = { id:'arc', net_name:'A', layer:'front_copper', width:1, x1:0, y1:0, x2:10, y2:0, bulge:-1 };
  expect(pcbStateToBoard(boardToPcbState(boardWith({traces:[arc]}))).traces).toEqual([arc]);
});
