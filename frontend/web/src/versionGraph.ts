export type VersionSummary = {
  version: number;
  parent: number | null;
  created_at: number;
  message: string;
  content_hash: string;
};

export type VersionGraphRow = {
  version: VersionSummary;
  isHead: boolean;
  isRoot: boolean;
  hasLineAbove: boolean;
  lineAboveDashed: boolean;
  hasLineBelow: boolean;
  nonLinearParent: number | null;
};

/// Build commit-flow metadata for a newest-first version list.
export function buildVersionGraph(
  versions: VersionSummary[],
  hasWorkingNode: boolean,
  hasUncommittedChanges: boolean,
): VersionGraphRow[] {
  return versions.map((version, index) => {
    const isHead = index === 0;
    const isRoot = index === versions.length - 1 || version.parent === null;
    const hasLineAbove = index > 0 || hasWorkingNode;
    const lineAboveDashed = index === 0 && hasWorkingNode && hasUncommittedChanges;
    const hasLineBelow = index < versions.length - 1;
    const nextVersion = versions[index + 1]?.version ?? null;
    const nonLinearParent = version.parent !== null && version.parent !== nextVersion ? version.parent : null;
    return {
      version,
      isHead,
      isRoot,
      hasLineAbove,
      lineAboveDashed,
      hasLineBelow,
      nonLinearParent,
    };
  });
}
