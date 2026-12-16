import { describe, expect, it } from 'vitest';
import { filterTree, moduleTree } from './moduleTree';
import { resolveInstancePortPlacement } from './hierarchyCanvas';
import type { HierarchySummaryDto } from './types';

const h: HierarchySummaryDto = {
  top_module_id: 'sys',
  modules: ['10 Flash', '02 Power', '03A Buck', 'sys', 'not placed', '2b'].map((id) => ({
    id,
    name: id,
    interface_version: 1,
    port_count: 0,
    component_count: 0,
    instance_count: 0,
  })),
  instances: [
    ['sys', '10 Flash', 'M2'],
    ['sys', '02 Power', 'M10'],
    ['sys', '02 Power', 'M1'],
    ['02 Power', '03A Buck', 'M4'],
    ['sys', '2b', 'M6'],
  ].map(([parent_module_id, module_id, refdes]) => ({
    parent_module_id,
    module_id,
    refdes,
    instance_id: refdes,
    expected_interface_version: 1,
  })),
};
describe('sheet navigator', () => {
  it('pins top, sorts sibling numbers and preserves actual parentage', () => {
    const [root, unused] = moduleTree(h);
    expect(root.module.id).toBe('sys');
    expect(root.children.map((c) => c.module.name)).toEqual(['02 Power', '2b', '10 Flash']);
    expect(root.children[0].instances.map((i) => i.refdes)).toEqual(['M1', 'M10']);
    expect(unused.detached).toBe(true);
    expect(filterTree(root.children, 'm4')[0].children[0].path).toEqual(['sys', '02 Power', '03A Buck']);
  });
  it('stops recursion on invalid cycles', () => {
    const cyclic = {
      ...h,
      instances: [...h.instances, { ...h.instances[0], parent_module_id: '03A Buck', module_id: 'sys' }],
    };
    expect(moduleTree(cyclic)[0].children[0].children[0].children).toHaveLength(0);
  });
});
it('snaps all four sides with unambiguous corner offsets', () => {
  const at = (x: number, y: number) => resolveInstancePortPlacement({ x, y }, 200, 120);
  expect(at(78, 3)).toEqual({ side: 'top', offsetX: 80, offsetY: 0 });
  expect(at(94, 127)).toEqual({ side: 'bottom', offsetX: 100, offsetY: 120 });
  expect(at(0, 0)).toEqual({ side: 'left', offsetX: 0, offsetY: 20 });
  expect(at(200, 119)).toEqual({ side: 'right', offsetX: 200, offsetY: 100 });
});
