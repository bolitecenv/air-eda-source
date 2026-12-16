import { describe, expect, it } from 'vitest';
import { moveItem, removeFolder } from './sheetNavigation';

describe('sheet navigator', () => {
  const nav = {
    folders: [
      { name: 'Power', module_ids: ['a', 'b'] },
      { name: 'IO', module_ids: [] },
    ],
    unfiled: ['c'],
  };
  it('reorders and transfers sheets without changing the source', () => {
    const first = moveItem(nav, { sheet: 'b' }, 0, 'a');
    expect(first.folders[0].module_ids).toEqual(['b', 'a']);
    const second = moveItem(first, { sheet: 'a' }, 1);
    expect(second.folders[0].module_ids).toEqual(['b']);
    expect(second.folders[1].module_ids).toEqual(['a']);
    expect(moveItem(second, { sheet: 'b' }, -1, 'c').unfiled).toEqual(['b', 'c']);
    expect(nav.folders[0].module_ids).toEqual(['a', 'b']);
  });
  it('keeps sheets when folders move or dissolve', () => {
    const moved = moveItem(nav, { folder: 0 }, -1);
    expect(moved.folders[1]).toEqual(nav.folders[0]);
    expect(removeFolder(moved, 1).unfiled).toEqual(['c', 'a', 'b']);
  });
  it('ignores unknown sheets and self drops', () => {
    expect(moveItem(nav, { sheet: 'system' }, 0)).toBe(nav);
    expect(moveItem(nav, { sheet: 'a' }, 0, 'a')).toBe(nav);
  });
});
