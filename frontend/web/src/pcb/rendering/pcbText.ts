import type { BoardTextDto } from '../boardSync';
import type { PcbLayerId } from '../types';

export const TEXT_LAYERS: PcbLayerId[] = ['silkscreen', 'silkscreen_back', 'front_fab', 'back_fab', 'user_comments', 'user_drawings'];
export const isEditableText = (text: BoardTextDto) => !text.owner_part_id && text.id.startsWith('pcb-text-');
export const textLayerId = (layer: string): PcbLayerId => (layer === 'front_silkscreen' ? 'silkscreen' : layer === 'back_silkscreen' ? 'silkscreen_back' : layer) as PcbLayerId;
export const textServerLayer = (layer: PcbLayerId): string => layer === 'silkscreen' ? 'front_silkscreen' : layer === 'silkscreen_back' ? 'back_silkscreen' : layer;
export function translateText(text: BoardTextDto, dx: number, dy: number): BoardTextDto {
  return { ...text, position: [text.position[0]+dx,text.position[1]+dy], strokes: text.strokes.map((s) => ({...s, points:s.points.map(([x,y]) => [x+dx,y+dy])})) };
}
export function rotateText(text: BoardTextDto, degrees: number): BoardTextDto {
  const angle = degrees*Math.PI/180, c=Math.cos(angle), s=Math.sin(angle), [cx,cy]=text.position;
  return { ...text, rotation: (text.rotation+degrees+360)%360, strokes: text.strokes.map((stroke) => ({...stroke, points:stroke.points.map(([x,y]) => [cx+(x-cx)*c-(y-cy)*s,cy+(x-cx)*s+(y-cy)*c])})) };
}
export function textBounds(text: BoardTextDto) {
  const points = text.strokes.flatMap((s) => s.points);
  const margin = Math.max(text.thickness/2,1);
  return { x1: Math.min(...points.map((p)=>p[0]))-margin, y1: Math.min(...points.map((p)=>p[1]))-margin, x2: Math.max(...points.map((p)=>p[0]))+margin, y2: Math.max(...points.map((p)=>p[1]))+margin };
}

/** Stroke widths in canvas units. Documentation layers have no print minimum. */
export function textMinimumWidth(layer: PcbLayerId, silkMinimum: number): number {
  return layer === 'silkscreen' || layer === 'silkscreen_back' ? Math.max(1.5, silkMinimum) : 0.5;
}

// Remove binary floating-point noise from mm inputs and the HTML step base.
export function textMillimeters(units: number): number {
  return Number((units / 10).toFixed(8));
}
