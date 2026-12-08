import { describe, expect, it } from 'vitest';
import { prepareBoardEdits } from './boardEdits';
import { boardToPcbState, pcbStateToBoard, type BoardDto } from './boardSync';

const visible = { id: 'v1', x: 12, y: 20, diameter: 6, drill: 2 };
const hidden = { ...visible, id: 'server-only' };

describe('guarded PCB saves', () => {
  it('compares canvas defaults while guarding the original record and retaining unshown records', () => {
    const raw: BoardDto = { vias: [visible, hidden], layer_count: 4 };
    const base = pcbStateToBoard({ ...boardToPcbState({ vias: [visible] }), layerCount: 4 });
    expect(prepareBoardEdits(raw, base, base).edits).toEqual({});
    const next = { ...base, vias: base.vias!.map(v => ({ ...v, x: 32 })) };
    const expected = { ...visible, x: 32 };
    const { edits, written } = prepareBoardEdits(raw, base, next);
    expect(edits).toEqual({ vias: [{ before: visible, after: expected }] });
    expect(written.vias).toEqual([expected, hidden]);
    expect(raw.vias).toEqual([visible, hidden]);
  });

  it('distinguishes addition, removal and changes to the layer count', () => {
    const raw = { vias: [visible], layer_count: 2 };
    const next = { vias: [hidden], layer_count: 4 };
    expect(prepareBoardEdits(raw, raw, next).edits).toEqual({
      vias: [{ before: visible, after: null }, { before: null, after: hidden }],
      layer_count: { before: 2, after: 4 },
    });
  });
});
