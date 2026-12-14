export type Finish = 'ENIG' | 'Lead-free HASL' | 'OSP';
export type Profile = { layer_count: number; hdi_steps: number; finish: Finish; thickness_mm?: number };
export type Ply = {
  name: string;
  kind: 'copper' | 'prepreg' | 'core' | 'solder_mask' | 'solder_paste' | 'silkscreen';
  copper_layer?: string;
  thickness_mm?: number;
  material?: string;
  epsilon_r?: number;
  loss_tangent?: number;
};
export type Stackup = {
  layers: Ply[];
  board_thickness_mm?: number;
  copper_finish?: string;
  impedance_controlled?: boolean;
};
export const initialProfile: Profile = { layer_count: 2, hdi_steps: 0, finish: 'ENIG' };
export const orders = (count: number) => [0, 1, 2, 3].filter((n) => n * 2 + 2 <= count);
export function buildUp(count: number, n: number) {
  return n ? [n, count - 2 * n, n].join('+') : String(count);
}
// Template only. Never invent physical thicknesses or dielectric properties.
export function template(p: Profile): Stackup {
  const layers: Ply[] = [];
  for (let i = 0; i < p.layer_count; i++) {
    if (i) {
      const build = i <= p.hdi_steps || i >= p.layer_count - p.hdi_steps;
      layers.push({ name: 'D' + i, kind: build || (i - p.hdi_steps) % 2 === 0 ? 'prepreg' : 'core' });
    }
    layers.push({
      name: 'L' + (i + 1),
      kind: 'copper',
      copper_layer: i === 0 ? 'front_copper' : i === p.layer_count - 1 ? 'back_copper' : 'in' + i + '_copper',
    });
  }
  return { layers, board_thickness_mm: p.thickness_mm, copper_finish: p.finish };
}
