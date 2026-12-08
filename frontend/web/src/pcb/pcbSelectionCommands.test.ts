import { afterEach, describe, expect, it, vi } from 'vitest';
import { createPcbSelectionCommands } from './pcbSelectionCommands';
import type { PcbPart } from './types';

function fixture() {
  let parts: PcbPart[] = ['fixed', 'free'].map((id) => ({
    id, componentId: id, sourceKey: id, refdes: id, footprint: 'Test:R',
    x: 40, y: 50, layer: 'front_copper', rotation: 270, locked: id === 'fixed',
  }));
  const params = {
    projectId: 'board', setProject: vi.fn(), parts,
    selected: { kind: 'part' as const, id: 'fixed' }, selectedPartIds: ['fixed', 'free'],
    selectedItems: [{ kind: 'part' as const, id: 'fixed' }, { kind: 'part' as const, id: 'free' }, { kind: 'trace' as const, id: 'wire' }],
    setParts: vi.fn<Parameters<typeof createPcbSelectionCommands>[0]['setParts']>((next) => { parts = typeof next === 'function' ? next(parts) : next; }),
    setTraces: vi.fn(), setDrawings: vi.fn(), setTexts: vi.fn(), setVias: vi.fn(),
    clearSelection: vi.fn(), pushHistory: vi.fn(), flushPendingWrite: vi.fn(async () => {}),
    applyServerBoard: vi.fn(), setStatus: vi.fn(),
    zoneTool: { editingZoneId: null, remove: vi.fn(async () => {}) },
    textTool: { setSettings: vi.fn() },
  } satisfies Parameters<typeof createPcbSelectionCommands>[0];
  return { params, parts: () => parts, commands: createPcbSelectionCommands(params) };
}

afterEach(() => vi.unstubAllGlobals());

describe('PCB selection edits', () => {
  it('rotates, flips and deletes the unlocked part while retaining a locked part in a mixed selection', () => {
    const { params, commands, parts } = fixture();
    const locked = parts()[0];
    commands.rotateSelectedParts(180);
    expect(parts()[0]).toBe(locked);
    expect(parts()[1]).toMatchObject({ rotation: 90, x: 40, y: 50 });
    commands.flipSelectedParts();
    expect(parts()[0]).toBe(locked);
    expect(parts()[1].flipped).toBe(true);
    commands.deleteSelectedItem();
    expect(parts()).toEqual([locked]);
    const removeTraces = params.setTraces.mock.calls[0][0];
    expect(removeTraces([{ id: 'wire' }, { id: 'retained' }])).toEqual([{ id: 'retained' }]);
    expect(params.pushHistory).toHaveBeenCalledTimes(3);
    expect(params.clearSelection).toHaveBeenCalledOnce();
  });

  it('waits for pending placement writes before changing a lock and adopts only the server board', async () => {
    const { params, commands } = fixture();
    let release!: () => void;
    params.flushPendingWrite.mockImplementation(() => new Promise<void>((resolve) => { release = resolve; }));
    const project = { id: 'board', board: { parts: [], traces: [], vias: [] } };
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({ project })));
    vi.stubGlobal('fetch', fetchMock);
    const locking = commands.setSelectedPartLock(false);
    expect(fetchMock).not.toHaveBeenCalled();
    expect(params.setParts).not.toHaveBeenCalled();
    release();
    await locking;
    expect(JSON.parse(fetchMock.mock.calls[0][1].body).operations).toEqual([
      { op: 'set_part_lock', part_id: 'fixed', lock: null },
    ]);
    expect(params.setProject).toHaveBeenCalledWith(project);
    expect(params.applyServerBoard).toHaveBeenCalledWith(project.board, 'Released fixed', false);
    expect(params.pushHistory).not.toHaveBeenCalled();
  });

  it('retains the local board when a lock request is rejected', async () => {
    const { params, commands, parts } = fixture();
    const before = parts();
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response('stale board', { status: 409 })));
    await commands.setSelectedPartLock(false);
    expect(parts()).toBe(before);
    expect(params.applyServerBoard).not.toHaveBeenCalled();
    expect(params.setProject).not.toHaveBeenCalled();
    expect(params.setStatus).toHaveBeenLastCalledWith('Release failed: 409 stale board');
  });
});
