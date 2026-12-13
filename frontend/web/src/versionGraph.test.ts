import { describe, expect, it } from 'vitest';
import { buildVersionGraph, type VersionSummary } from './versionGraph';

function version(num: number, parent: number | null): VersionSummary {
  return {
    version: num,
    parent,
    created_at: 1700000000 + num * 60,
    message: `Milestone ${num}`,
    content_hash: `hash${num}`.padEnd(12, '0'),
  };
}

describe('buildVersionGraph', () => {
  it('returns an empty list when no versions exist', () => {
    expect(buildVersionGraph([], true, true)).toEqual([]);
  });

  it('marks a single version as both head and root and links to a dirty working node', () => {
    const rows = buildVersionGraph([version(1, null)], true, true);
    expect(rows).toEqual([
      {
        version: version(1, null),
        isHead: true,
        isRoot: true,
        hasLineAbove: true,
        lineAboveDashed: true,
        hasLineBelow: false,
        nonLinearParent: null,
      },
    ]);
  });

  it('builds linear commit-flow rails without dashed above line when clean or read-only', () => {
    const rowsClean = buildVersionGraph([version(3, 2), version(2, 1), version(1, null)], true, false);
    expect(rowsClean.map((row) => ({
      v: row.version.version,
      isHead: row.isHead,
      isRoot: row.isRoot,
      hasLineAbove: row.hasLineAbove,
      lineAboveDashed: row.lineAboveDashed,
      hasLineBelow: row.hasLineBelow,
      nonLinearParent: row.nonLinearParent,
    }))).toEqual([
      { v: 3, isHead: true, isRoot: false, hasLineAbove: true, lineAboveDashed: false, hasLineBelow: true, nonLinearParent: null },
      { v: 2, isHead: false, isRoot: false, hasLineAbove: true, lineAboveDashed: false, hasLineBelow: true, nonLinearParent: null },
      { v: 1, isHead: false, isRoot: true, hasLineAbove: true, lineAboveDashed: false, hasLineBelow: false, nonLinearParent: null },
    ]);

    const rowsNoWorking = buildVersionGraph([version(2, 1), version(1, null)], false, false);
    expect(rowsNoWorking[0].hasLineAbove).toBe(false);
    expect(rowsNoWorking[0].lineAboveDashed).toBe(false);
  });

  it('detects a non-linear parent jump such as after restoring an older version', () => {
    const rows = buildVersionGraph([version(4, 1), version(3, 2), version(2, 1), version(1, null)], false, false);
    expect(rows[0].nonLinearParent).toBe(1);
    expect(rows[1].nonLinearParent).toBeNull();
  });
});
