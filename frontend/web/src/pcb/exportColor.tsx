import { createRoot } from 'react-dom/client';
import { flushSync } from 'react-dom';
import { PrintFace } from './ColorSilkPanel';
import { proof } from './silkProof';
import {
  bridgePackage,
  convertBoard,
  type PrintModel,
  type ProjectSnapshot,
  type Registration,
  type ResolvedPad,
} from './easyedaColor';

async function png(svg: SVGSVGElement) {
  const file = await proof(svg, 'png', 600);
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(Error('silk.limit'));
    reader.readAsDataURL(file);
  });
}

export async function exportColor(
  base: string,
  json: <T>(path: string) => Promise<T>,
  revision: () => Promise<string>,
) {
  const start = await revision();
  const response = await fetch(base + '/board/artwork', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ action: 'registration', include_copper: true }),
  });
  if (!response.ok) throw Error('bridge.rules');
  const reg: Registration = await response.json();
  if (!start || reg.revision !== start) throw Error('silk.retry');
  const [project, { pads }, model] = await Promise.all([
    json<ProjectSnapshot>(''),
    json<{ pads: ResolvedPad[] }>('/board/pads'),
    json<PrintModel>('/board/render-model'),
  ]);
  const { bounds, data } = convertBoard(project, pads, model, reg);
  const holder = document.createElement('div');
  const root = createRoot(holder);
  const images: string[] = [];
  try {
    for (const side of ['front', 'back'] as const) {
      const drawings = (project.board.traces ?? [])
        .filter(
          (t) =>
            t.layer === side + '_silkscreen' ||
            t.layer === (side === 'front' ? 'silkscreen' : 'silkscreen_back'),
        )
        .map((t) => ({
          ...t,
          layer: side === 'front' ? ('silkscreen' as const) : ('silkscreen_back' as const),
        }));
      flushSync(() =>
        root.render(
          <PrintFace
            side={side}
            colors={project.board.color_silk!}
            mask={model.mask.find((m) => m.side === side)!}
            bounds={bounds}
            outline={'M' + reg.profile.join('L') + 'Z'}
            drawings={drawings}
            art={project.board.artworks ?? []}
            silk={model.silk.map((s) => ({ ...s, partId: s.part_id ?? '' }))}
          />,
        ),
      );
      images.push(await png(holder.querySelector('svg')!));
    }
  } finally {
    root.unmount();
  }
  const bundle = bridgePackage(data, images, start);
  if ((await revision()) !== start) throw Error('silk.retry');
  return { ...bundle, suffix: start.slice(-8) };
}
