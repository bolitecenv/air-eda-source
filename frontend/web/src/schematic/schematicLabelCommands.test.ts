import { afterEach, describe, expect, it, vi } from 'vitest';
import { createSchematicLabelCommands } from './schematicLabelCommands';
import type { SchematicPoint } from './types';

function fixture() {
  const labelPositionsRef = { current: {
    'netlabel:0:OLD': { x: 100, y: 200 },
    'netlabel:0:NEW': { x: 300, y: 400 },
    'netlabel:1:OLD': { x: 500, y: 600 },
  } as Record<string, SchematicPoint> };
  const fetchMock = vi.fn<typeof fetch>().mockResolvedValue(new Response('{}'));
  vi.stubGlobal('fetch', fetchMock);
  const params = {
    props: { selectedComponentIds: ['chip#0'], canEditLayout: true, canEditCircuit: true,
      layoutEndpoint: '/layout', onLayoutPersisted: vi.fn(), onLabelPin: vi.fn(async () => {}),
      onBeginLayoutChange: vi.fn() },
    hierarchyCanvas: { netLabels: [], terminals: [], labels: ['chip:1', 'other:1'].map(pin => ({
      key: `label:${pin}`, pin, name: 'OLD', x: 0, y: 0, anchor: 'start' as const,
      pin_x: 0, pin_y: 0, default_x: 0, default_y: 0, connected: true,
    })) },
    sheetSelection: { clear: vi.fn(), select: vi.fn(), selectedLabelKey: 'netlabel:0:OLD' },
    selectionFilter: { labels: true }, labelPositionsRef,
    dropLabelPlacement: vi.fn((key: string) => {
      const next = { ...labelPositionsRef.current };
      delete next[key];
      return labelPositionsRef.current = next;
    }),
    clearLabelPlacement: vi.fn(async (_key: string) => {}),
    placeLabelPlacement: vi.fn(async (key: string, at: SchematicPoint) => {
      labelPositionsRef.current = { ...labelPositionsRef.current, [key]: at };
    }),
    labelMirrors: new Set(['netlabel:0:OLD', 'netlabel:0:NEW']), setLabelMirrors: vi.fn(),
  } satisfies Parameters<typeof createSchematicLabelCommands>[0];
  return { params, fetchMock, commands: createSchematicLabelCommands(params) };
}

afterEach(() => vi.unstubAllGlobals());

describe('schematic label edits', () => {
  it('deletes free labels in one write and skips pins on components deleted with them', async () => {
    const { params, commands, fetchMock } = fixture();
    expect(commands.deleteLabelSet([
      'netlabel:0:OLD', 'netlabel:1:OLD', 'label:chip:1', 'label:other:1',
    ])).toBe(true);
    await vi.waitFor(() => expect(params.clearLabelPlacement).toHaveBeenCalledWith('label:other:1'));
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(JSON.parse(fetchMock.mock.calls[0][1]?.body as string)).toEqual({
      labels: { 'netlabel:0:NEW': { x: 300, y: 400 } }, label_mirrors: ['netlabel:0:NEW'],
    });
    expect(params.props.onLabelPin.mock.calls).toEqual([['other:1', '']]);
  });

  it('renames a mirrored label without moving it or overwriting another label of the new name', async () => {
    const { params, commands, fetchMock } = fixture();
    await commands.renameLabel('netlabel:0:OLD', 'NEW');
    expect(params.labelPositionsRef.current).toEqual({
      'netlabel:0:NEW': { x: 300, y: 400 }, 'netlabel:1:NEW': { x: 100, y: 200 },
      'netlabel:1:OLD': { x: 500, y: 600 },
    });
    expect(JSON.parse(fetchMock.mock.calls[0][1]?.body as string)).toEqual({
      label_mirrors: ['netlabel:0:NEW', 'netlabel:1:NEW'],
    });
    expect(params.sheetSelection.select).toHaveBeenCalledWith('netlabel:1:NEW');
    expect(params.props.onBeginLayoutChange).toHaveBeenCalledOnce();
  });

  it('prunes deleted wire names while retaining live wire and pin-stub placements', () => {
    const { params, commands } = fixture();
    Object.assign(params.labelPositionsRef.current, {
      'net-label:live': { x: 1, y: 1 }, 'net-label:live:pin': { x: 2, y: 2 },
      'net-label:gone': { x: 3, y: 3 }, 'net-label:gone:pin': { x: 4, y: 4 },
    });
    commands.dropStaleWireNamePlacements(new Set(['live']));
    expect(params.clearLabelPlacement.mock.calls).toEqual([['net-label:gone'], ['net-label:gone:pin']]);
  });
});
