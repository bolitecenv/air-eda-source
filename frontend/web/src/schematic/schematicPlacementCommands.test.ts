import { afterEach, describe, expect, it, vi } from 'vitest';
import { createSchematicPlacementCommands } from './schematicPlacementCommands';
import { useChangeSets } from './useChangeSets';
import type { SymbolGraphic } from './symbolGraphics';
import type { SchematicProjectDto } from './types';

function fixture() {
  const events: string[] = [];
  const project: SchematicProjectDto = {
    id: 'placement', name: 'Placement',
    schematic: { components: [{ id: 'cmp-3', refdes: 'R9', value: '10k', footprint_ref: 'R_0603' }], nets: [] },
    board: { footprints: [] }, constraints: { rules: [] },
  };
  const graphic: SymbolGraphic = {
    name: 'power:VCC', symbol_name: '+3V3', reference: '#PWR', primitives: [],
    pins: [{ x: 0, y: 0, length: 1, angle: 0, number: '1', name: '+3V3' }],
  };
  const fetchMock = vi.fn<typeof fetch>(async () => {
    events.push('commit');
    return new Response(JSON.stringify({ project, applied_changeset_id: 'placed' }));
  });
  vi.stubGlobal('fetch', fetchMock);
  const params = {
    project, componentCount: 5, moduleParentId: 'child', selectedComponentId: null,
    changeSets: useChangeSets({ projectId: project.id, circuitModuleId: 'child',
      ensureProjectExists: vi.fn(), setProject: vi.fn() }),
    symbolLibraryItems: [], symbolGraphics: {},
    loadSymbolGraphics: vi.fn(async () => { events.push('load'); return { 'power:VCC': graphic }; }),
    seedComponentPlacement: vi.fn(() => { events.push('seed-part'); }),
    seedInstancePlacement: vi.fn(() => { events.push('seed-instance'); }),
    flushLayoutWrite: vi.fn(async () => { events.push('flush'); }),
    nudgeComponent: vi.fn(), rotateComponent: vi.fn(), pushHistory: vi.fn(),
    setShowAddPartsOverlay: vi.fn(), setBusy: vi.fn(), setStatus: vi.fn(),
  } satisfies Parameters<typeof createSchematicPlacementCommands>[0];
  return { events, params, fetchMock, commands: createSchematicPlacementCommands(params) };
}

afterEach(() => vi.unstubAllGlobals());

describe('schematic placement sequencing', () => {
  it('loads library geometry, seeds the drop, commits power connectivity atomically, then flushes', async () => {
    const { params, commands, events, fetchMock } = fixture();
    await commands.placeSymbolGraphicToSchematic('power:VCC', { x: 120, y: 240 });
    expect(events).toEqual(['load', 'seed-part', 'commit', 'flush']);
    expect(params.seedComponentPlacement).toHaveBeenCalledWith('cmp-10', { x: 120, y: 240 });
    const request = JSON.parse(fetchMock.mock.calls[0][1]?.body as string);
    expect(request.operations).toEqual([
      { op: 'add_module_component', module_id: 'child', component: {
        id: 'cmp-10', refdes: '#PWR10', value: '+3V3', footprint_ref: 'UNKNOWN_FOOTPRINT', symbol_ref: 'power:VCC',
      } },
      { op: 'connect_module_component_pin', module_id: 'child', net_name: '+3V3', component_id: 'cmp-10', pin: '1' },
    ]);
    expect(params.setShowAddPartsOverlay).toHaveBeenCalledWith(false);
    expect(params.setBusy).toHaveBeenLastCalledWith(false);
  });

  it('creates a module and its instance together after seeding the placement', async () => {
    const { commands, params, events, fetchMock } = fixture();
    await expect(commands.createModuleAndPlaceInstance({ moduleId: ' power ', moduleName: ' Power ',
      description: null, instanceId: ' power-1 ', refdes: ' P1 ' }, { x: 30, y: 50 })).resolves.toBe(true);
    expect(events).toEqual(['seed-instance', 'commit', 'flush']);
    expect(params.seedInstancePlacement).toHaveBeenCalledWith('power-1', { x: 30, y: 50, width: 180, height: 80 });
    const request = JSON.parse(fetchMock.mock.calls[0][1]?.body as string);
    expect(request.operations.map((op: { op: string }) => op.op)).toEqual(['create_module', 'instantiate_module']);
    expect(request.operations[1]).toMatchObject({ parent_module_id: 'child', instance: { module_id: 'power', id: 'power-1', refdes: 'P1' } });
  });

  it('uses drawn custom bounds for created module instances and enforces minimum dimensions', async () => {
    const { commands, params } = fixture();
    await expect(commands.createModuleAndPlaceInstance({
      moduleId: 'usb-if',
      moduleName: 'USB IF',
      description: null,
      instanceId: 'inst-usb-if',
      refdes: 'M2',
    }, { x: 100, y: 120, width: 320, height: 160 })).resolves.toBe(true);
    expect(params.seedInstancePlacement).toHaveBeenCalledWith('inst-usb-if', { x: 100, y: 120, width: 320, height: 160 });

    await expect(commands.createModuleAndPlaceInstance({
      moduleId: 'tiny',
      moduleName: 'Tiny',
      description: null,
      instanceId: 'inst-tiny',
      refdes: 'M3',
    }, { x: 40, y: 60, width: 50, height: 40 })).resolves.toBe(true);
    expect(params.seedInstancePlacement).toHaveBeenLastCalledWith('inst-tiny', { x: 40, y: 60, width: 180, height: 80 });
  });

  it('does not flush or close the library when component creation is rejected', async () => {
    const { commands, params, fetchMock } = fixture();
    fetchMock.mockResolvedValue(new Response('rejected', { status: 422 }));
    await commands.placeSymbolGraphicToSchematic('power:VCC', { x: 10, y: 20 });
    expect(params.flushLayoutWrite).not.toHaveBeenCalled();
    expect(params.setShowAddPartsOverlay).not.toHaveBeenCalled();
    expect(params.setBusy).toHaveBeenLastCalledWith(false);
    expect(params.setStatus).toHaveBeenLastCalledWith({ ja: expect.stringContaining('422'), en: expect.stringContaining('422'), 'zh-CN': expect.stringContaining('422'), 'zh-TW': expect.stringContaining('422') });
  });

  it('nudges and rotates all components in a multi-selection together', () => {
    const { params } = fixture();
    const commands = createSchematicPlacementCommands({
      ...params,
      selectedComponentId: null,
      selectedComponentIds: ['cmp-1#0', 'cmp-2#1'],
    });
    commands.nudgeSelected(20, -20);
    expect(params.nudgeComponent).toHaveBeenCalledTimes(2);
    expect(params.nudgeComponent).toHaveBeenNthCalledWith(1, 'cmp-1#0', 20, -20);
    expect(params.nudgeComponent).toHaveBeenNthCalledWith(2, 'cmp-2#1', 20, -20);

    commands.rotateSelectedComponent(90);
    expect(params.rotateComponent).toHaveBeenCalledTimes(2);
    expect(params.rotateComponent).toHaveBeenNthCalledWith(1, 'cmp-1#0', 90);
    expect(params.rotateComponent).toHaveBeenNthCalledWith(2, 'cmp-2#1', 90);
  });
});
