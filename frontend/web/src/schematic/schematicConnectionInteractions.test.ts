import type { MouseEvent } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { createSchematicConnectionInteractions } from './schematicConnectionInteractions';

type Params = Parameters<typeof createSchematicConnectionInteractions>[0];
function fixture() {
  const params = {
    props: { canEditLayout: true, canEditCircuit: true, netNameOfPin: vi.fn(() => 'DATA'),
      onReconnectLabel: vi.fn(async () => true), onBeginLayoutChange: vi.fn(),
      onSelectComponent: vi.fn(), onSelectComponents: vi.fn(), onSelectNetLine: vi.fn(), onEditSchematicWire: vi.fn() },
    toolMode: 'wire' as const, wireStartPin: 'source:1', wireStartPoint: { x: 0, y: 0 },
    heldConnection: { heldPort: null, abandon: vi.fn(), takePinLabel: vi.fn(), pressPort: vi.fn(), pressNetLabel: vi.fn() },
    sheetSelection: { select: vi.fn(), clear: vi.fn() }, selectionFilter: { labels: true },
    onPinMouseClick: vi.fn(), resetWireInteraction: vi.fn(), clearLabelPlacement: vi.fn(async () => {}),
    rawCanvasPoint: vi.fn(() => ({ x: 15, y: 25 })), canvasPoint: vi.fn(() => ({ x: 20, y: 20 })),
    beginLabelPlacementDrag: vi.fn(), resolveWireTarget: vi.fn<Params['resolveWireTarget']>(),
    closeWireAt: vi.fn(() => true), beginWireAt: vi.fn(), selectNetLine: vi.fn(),
    setLabelTarget: vi.fn(), setLabelDraft: vi.fn(), commitHierLabelPlacement: vi.fn(async () => {}),
  } satisfies Params;
  const event = { button: 0, preventDefault: vi.fn(), stopPropagation: vi.fn() } as unknown as MouseEvent<SVGPathElement>;
  return { params, event, commands: createSchematicConnectionInteractions(params) };
}

describe('schematic tool coordination', () => {
  it('uses the resolved wire target and abandons a held label only after closing the run', async () => {
    const { params, commands, event } = fixture();
    params.resolveWireTarget.mockResolvedValue({ kind: 'wire', pin: null, x: 18, y: 29 });
    commands.handleWireClick({ key: 'wire', name: 'DATA', x1: 0, y1: 0, x2: 100, y2: 0 }, event);
    await vi.waitFor(() => expect(params.closeWireAt).toHaveBeenCalledWith({ x: 18, y: 29 }));
    expect(params.resolveWireTarget).toHaveBeenCalledWith({ x: 15, y: 25 });
    expect(params.heldConnection.abandon).toHaveBeenCalledOnce();
    expect(params.beginWireAt).not.toHaveBeenCalled();
    expect(params.selectNetLine).not.toHaveBeenCalled();
  });

  it('keeps a pin label and wire gesture until its reconnect command succeeds', async () => {
    const { params, event, commands } = fixture();
    const label = { key: 'pin-label', x: 20, y: 30, name: 'DATA', pin: 'target:1', connected: false };
    let finish!: (success: boolean) => void;
    params.props.onReconnectLabel.mockImplementation(() => new Promise<boolean>((resolve) => { finish = resolve; }));
    commands.beginLabelDrag(label, event);
    expect(params.props.onReconnectLabel).toHaveBeenCalledWith('target:1', 'source:1', 'DATA');
    expect(params.clearLabelPlacement).not.toHaveBeenCalled();
    finish(false);
    await Promise.resolve();
    expect(params.resetWireInteraction).not.toHaveBeenCalled();
    commands.beginLabelDrag(label, event);
    finish(true);
    await vi.waitFor(() => expect(params.clearLabelPlacement).toHaveBeenCalledWith('pin-label'));
    expect(params.heldConnection.abandon).toHaveBeenCalledOnce();
    expect(params.resetWireInteraction).toHaveBeenCalledOnce();
    expect(params.beginLabelPlacementDrag).not.toHaveBeenCalled();
  });

  it('gates layout drags by the selection filter and clears other selections only for an accepted drag', () => {
    const { params, event } = fixture();
    const label = { key: 'label', x: 20, y: 30 };
    createSchematicConnectionInteractions({ ...params, toolMode: 'select', selectionFilter: { labels: false } }).beginLabelDrag(label, event);
    expect(params.props.onBeginLayoutChange).not.toHaveBeenCalled();
    createSchematicConnectionInteractions({ ...params, toolMode: 'move' }).beginLabelDrag(label, event);
    expect(params.props.onBeginLayoutChange).toHaveBeenCalledOnce();
    expect(params.beginLabelPlacementDrag).toHaveBeenCalledWith('label', { x: 20, y: 30 }, { x: 15, y: 25 });
    expect(params.props.onSelectComponent).toHaveBeenCalledWith(null);
    expect(params.props.onSelectComponents).toHaveBeenCalledWith([]);
    expect(params.props.onSelectNetLine).toHaveBeenCalledWith(null);
  });

  it('delegates dragging a label inside a multi-selection to group drag without clearing selection', () => {
    const { params, event } = fixture();
    const onStartGroupDrag = vi.fn();
    const label = { key: 'netlabel:0:VIN', x: 20, y: 30 };
    createSchematicConnectionInteractions({
      ...params,
      toolMode: 'select',
      canStartGroupDrag: (key) => key === 'netlabel:0:VIN',
      onStartGroupDrag,
    }).beginLabelDrag(label, event);

    expect(onStartGroupDrag).toHaveBeenCalledOnce();
    expect(params.beginLabelPlacementDrag).not.toHaveBeenCalled();
    expect(params.props.onSelectComponents).not.toHaveBeenCalled();
  });
});
