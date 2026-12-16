import { afterEach, describe, expect, it, vi } from 'vitest';
import { createSchematicWireCommands } from './schematicWireCommands';
import type { SchematicProjectDto } from './types';
import { useChangeSets } from './useChangeSets';

const project: SchematicProjectDto = {
  id: 'project', name: 'Circuit',
  schematic: { components: [], nets: [{ name: 'STALE', pins: ['chip:1'] }] },
  board: { footprints: [] }, constraints: { rules: [] },
};

function fixture(moduleId: string | null = 'child') {
  const setProject = vi.fn();
  const onChildCircuitCommitted = vi.fn<(id: string) => void | Promise<void>>();
  const params = {
    projectId: project.id, circuitModuleId: moduleId, onChildCircuitCommitted,
    setProject, setSheetRevision: vi.fn(), setBusy: vi.fn(), setStatus: vi.fn(),
    setSelectedPins: vi.fn(), selectedNetLineKey: 'wire-1', setSelectedNetLineKey: vi.fn(),
    sheet: {
      pinAnchors: [{
        pin: 'chip:1', component_id: 'chip', x: 0, y: 0,
        placement_x: 0, placement_y: 0, connected: true, net_name: 'CURRENT'
      }]
    },
    allSchematicNetLines: [{ key: 'wire-1', name: 'CURRENT', authored: true, x1: 0, y1: 0, x2: 20, y2: 0 }],
    changeSets: useChangeSets({
      projectId: project.id, circuitModuleId: moduleId,
      ensureProjectExists: vi.fn(), setProject, onChildCircuitCommitted
    }),
  };
  const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({ project, applied_changeset_id: 'saved' })));
  vi.stubGlobal('fetch', fetchMock);
  return { params, fetchMock, commands: createSchematicWireCommands(params) };
}

afterEach(() => vi.unstubAllGlobals());

describe('schematic wire command boundary', () => {
  it('waits for the child projection before reporting a saved wire and clearing its selection', async () => {
    const { params, commands, fetchMock } = fixture();
    let release!: () => void;
    params.onChildCircuitCommitted.mockImplementation(() => new Promise<void>((resolve) => { release = resolve; }));
    const points = [{ x: 10, y: 20 }, { x: 50, y: 20 }];
    const saving = commands.addSchematicWire(points);
    await vi.waitFor(() => expect(params.onChildCircuitCommitted).toHaveBeenCalledWith('child'));
    expect(params.setProject).toHaveBeenCalledWith(project);
    expect(params.setSheetRevision.mock.calls[0][0](3)).toBe(4);
    expect(params.setBusy).toHaveBeenLastCalledWith(true);
    expect(params.setSelectedPins).not.toHaveBeenCalled();
    expect(JSON.parse(fetchMock.mock.calls[0][1].body)).toEqual({ module_id: 'child', command: { kind: 'add', points } });
    release();
    await expect(saving).resolves.toBe(true);
    expect(params.setSelectedPins).toHaveBeenCalledWith([]);
    expect(params.setBusy).toHaveBeenLastCalledWith(false);
  });

  it('keeps project and selection intact when an atomic label command is rejected', async () => {
    const { params, commands, fetchMock } = fixture(null);
    fetchMock.mockResolvedValue(new Response('invalid endpoint', { status: 422 }));
    await expect(commands.placeSchematicLabel('VCC', { x: 1, y: 2 }, 'chip:1')).resolves.toBe(false);
    expect(JSON.parse(fetchMock.mock.calls[0][1].body)).toEqual({
      module_id: 'module-top', command: {
        kind: 'place_label', name: 'VCC', at: { x: 1, y: 2 }, pin: 'chip:1',
      }
    });
    expect(params.setProject).not.toHaveBeenCalled();
    expect(params.setSelectedPins).not.toHaveBeenCalled();
    expect(params.onChildCircuitCommitted).not.toHaveBeenCalled();
    expect(params.setStatus).toHaveBeenLastCalledWith({ ja: expect.stringContaining('422 invalid endpoint'), en: expect.stringContaining('422 invalid endpoint'), 'zh-CN': expect.stringContaining('422 invalid endpoint'), 'zh-TW': expect.stringContaining('422 invalid endpoint') });
    expect(params.setBusy).toHaveBeenLastCalledWith(false);
  });

  it('reads the current sheet net and deletes authored geometry in the active module', async () => {
    const { params, commands, fetchMock } = fixture();
    expect(commands.findNetNameForPin('chip:1')).toBe('CURRENT');
    expect(commands.findNetNameForPin('missing:1')).toBeNull();
    await commands.deleteNetLineByKey('wire-1');
    expect(JSON.parse(fetchMock.mock.calls[0][1].body).operations).toEqual([
      { op: 'remove_schematic_wire', module_id: 'child', wire_id: 'wire-1' },
    ]);
    expect(params.setSelectedNetLineKey).toHaveBeenCalledWith(null);
    expect(params.onChildCircuitCommitted).toHaveBeenCalledWith('child');
    fetchMock.mockClear();
    await commands.deleteNetLineByKey('unknown');
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
