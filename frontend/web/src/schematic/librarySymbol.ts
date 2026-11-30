import type { SymbolGraphic, SymbolPin, SymbolPrimitive } from './symbolGraphics';

/** Component-v1 records keep whole-symbol geometry and concrete unit templates. */
export function librarySymbolGraphic(id: string, record: any): SymbolGraphic | null {
  const symbol = record.symbol;
  if (!symbol?.pins?.length) return null;
  const primitives = (items: any[] = []): SymbolPrimitive[] => items.map(p => {
    const kind = p.kind ?? p.type;
    if (kind === 'rectangle') return {kind, x1:p.x1 ?? p.x ?? 0, y1:p.y1 ?? p.y ?? 0,
      x2:p.x2 ?? (p.x ?? 0)+(p.w ?? 0), y2:p.y2 ?? (p.y ?? 0)+(p.h ?? 0)};
    if (kind === 'circle') return {kind, cx:p.cx ?? p.x ?? 0, cy:p.cy ?? p.y ?? 0, r:p.r ?? 1};
    if (kind === 'arc') return {...p,kind};
    return {kind:'polyline',points:p.points ?? []};
  });
  const pins = (items: any[] = []): SymbolPin[] => items.map(p => ({x:p.x ?? 0,y:p.y ?? 0,angle:p.angle ?? 0,
    length:p.length ?? 5.08,number:String(p.number ?? ''),name:p.name ?? null,pin_type:p.pin_type ?? p.type ?? null}));
  return {name:id, symbol_name:symbol.name?.trim() || symbol.source?.split(':').slice(1).join(':') || null,
    reference:symbol.designator_prefix ?? null,footprint:record.footprint?.name ?? null,mpn:record.mpn?.trim() || null,
    primitives:primitives(symbol.primitives),pins:pins(symbol.pins),
    units:(symbol.units ?? []).map((unit:any,index:number)=>({unit:unit.unit ?? (Number(unit.name) || index+1),
      label:unit.label ?? null,primitives:primitives(unit.primitives),pins:pins(unit.pins)}))};
}
