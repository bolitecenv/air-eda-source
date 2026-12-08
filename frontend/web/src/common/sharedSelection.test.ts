import { describe, expect, it } from 'vitest';
import { pcbSelectionItems, schematicSelectionItems, selectionSignature } from './sharedSelection';

describe('shared selection', () => {
  it('turns schematic instance keys into component and module-instance ids, once each', () => {
    expect(schematicSelectionItems(['cmp-u1#0', 'cmp-u1#1', 'symbol-unit:cmp-u1:unit-2', 'module-instance:hub', 'cmp-r2'])).toEqual([
      { kind: 'component', id: 'cmp-u1' },
      { kind: 'module_instance', id: 'hub' },
      { kind: 'component', id: 'cmp-r2' },
    ]);
  });

  it('merges the PCB single selection, multi-selection and part group', () => {
    expect(pcbSelectionItems(
      { kind: 'trace', id: 't1' },
      [{ kind: 'trace', id: 't1' }, { kind: 'via', id: 'v1' }],
      ['bp1'],
    )).toEqual([
      { kind: 'trace', id: 't1' },
      { kind: 'via', id: 'v1' },
      { kind: 'part', id: 'bp1' },
    ]);
  });

  it('signs a selection by content, not order', () => {
    const a = selectionSignature({ view: 'pcb', items: [{ kind: 'part', id: 'a' }, { kind: 'part', id: 'b' }] });
    const b = selectionSignature({ view: 'pcb', items: [{ kind: 'part', id: 'b' }, { kind: 'part', id: 'a' }] });
    expect(a).toBe(b);
    expect(selectionSignature({ view: 'schematic', moduleId: 'm', items: [] }))
      .not.toBe(selectionSignature({ view: 'schematic', moduleId: 'n', items: [] }));
  });
});
