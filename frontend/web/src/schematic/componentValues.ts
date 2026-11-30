import type { SymbolGraphic } from './symbolGraphics';
import type { SchematicProjectDto } from './types';

export function refdesPrefixFromSymbol(symbolRef: string): string {
  const normalized = symbolRef.trim().toUpperCase();
  if (normalized.startsWith('SW')) {
    return 'SW';
  }
  if (normalized.startsWith('BZ')) {
    return 'BZ';
  }
  return normalized.charAt(0) || 'U';
}

/// Reference prefixes whose value is a quantity the operator fills in. They
/// start as the bare prefix, as KiCad's Device:R starts as "R".
const PASSIVE_VALUE_PREFIXES = new Set(['R', 'C', 'L', 'FB']);

/// What a newly placed part's Value says. A library component is filed under a
/// slug of its footprint name ("r_0603_1608metric_pad0_98x0_95mm_handsolder"),
/// which is an id, not a value: prefer the part number, then the symbol's own
/// name, then the passive placeholder, and only then the id.
export function defaultComponentValue(
  graphic: Pick<SymbolGraphic, 'mpn' | 'symbol_name'> | undefined,
  referencePrefix: string,
  shortName: string,
): string {
  const mpn = graphic?.mpn?.trim();
  if (mpn) return mpn;
  const symbolName = graphic?.symbol_name?.trim();
  if (symbolName) return symbolName;
  if (PASSIVE_VALUE_PREFIXES.has(referencePrefix)) return referencePrefix;
  return shortName;
}

function parseTrailingNumber(text: string): number {
  const match = text.match(/(\d+)$/);
  return match ? Number(match[1]) : 0;
}

export function nextComponentIndex(project: SchematicProjectDto | null, componentCount: number): number {
  const components = project?.schematic.components ?? [];
  const maxExisting = components.reduce((currentMax, component) => {
    const idIndex = component.id.startsWith('cmp-') ? Number(component.id.slice(4)) || 0 : 0;
    const refIndex = parseTrailingNumber(component.refdes);
    return Math.max(currentMax, idIndex, refIndex);
  }, 0);

  return Math.max(maxExisting, componentCount) + 1;
}
