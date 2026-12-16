import { useEffect, useState } from 'react';
import { useText } from '../common/language';
import type { SheetSymbol, SheetWire, HierarchySheet } from './useSchematicSheet';

type Preview = {
  components: Record<string, { x: number; y: number; rotation: number }>;
  symbols: Record<string, SheetSymbol>;
  wires: SheetWire[];
  hierarchy?: HierarchySheet;
};
function Drawing({ data }: { data: Preview }) {
  const t = useText();
  let x0 = Infinity,
    y0 = Infinity,
    x1 = -Infinity,
    y1 = -Infinity;
  function include(x: number, y: number) {
    x0 = Math.min(x0, x);
    x1 = Math.max(x1, x);
    y0 = Math.min(y0, y);
    y1 = Math.max(y1, y);
  }
  const components = Object.entries(data.components).map(([id, pos]) => {
    const sym = data.symbols[id];
    if (!sym) return null;
    const { x, y, rotation } = pos;
    const { cx, cy, width, height } = sym;
    const theta = (rotation * Math.PI) / 180;
    for (const dx of [-cx, width - cx])
      for (const dy of [-cy, height - cy])
        include(
          x + cx + dx * Math.cos(theta) - dy * Math.sin(theta),
          y + cy + dx * Math.sin(theta) + dy * Math.cos(theta),
        );
    return (
      <g key={id} transform={`translate(${x} ${y}) rotate(${rotation} ${cx} ${cy})`}>
        {sym.primitives.length === 0 && <rect width={width} height={height} />}
        {sym.primitives.map((p, k) => {
          switch (p.kind) {
            case 'rectangle':
              return (
                <rect
                  key={k}
                  x={Math.min(p.x1, p.x2)}
                  y={Math.min(p.y1, p.y2)}
                  width={Math.abs(p.x2 - p.x1)}
                  height={Math.abs(p.y2 - p.y1)}
                />
              );
            case 'circle':
              return <circle key={k} cx={p.cx} cy={p.cy} r={p.r} />;
            case 'polyline':
              return <polyline key={k} points={p.points.join(' ')} />;
            case 'arc':
              return <path key={k} d={`M${p.x1},${p.y1} Q${p.xm},${p.ym} ${p.x2},${p.y2}`} />;
          }
        })}
        {sym.pins.map((p, i) => (
          <line key={i} x1={p.x} y1={p.y} x2={p.inner_x} y2={p.inner_y} />
        ))}
      </g>
    );
  });
  const blocks = data.hierarchy?.instances.map((b) => {
    include(b.x, b.y);
    include(b.x + b.width, b.y + b.height);
    return (
      <g key={b.id}>
        <rect x={b.x} y={b.y} width={b.width} height={b.height} fill="#d6ebe3" />
        {b.ports.map((p) => (
          <circle key={p.id} cx={p.x} cy={p.y} r={5} />
        ))}
      </g>
    );
  });
  const lines = data.wires.map((w) => {
    for (const [x, y] of w.points) include(x, y);
    return <polyline key={w.key} points={w.points.join(' ')} />;
  });
  if (!Number.isFinite(x0)) return <small>{t('配置なし', 'No placed symbols')}</small>;
  return (
    <svg
      className="sheet-mini"
      aria-label={t('シートのプレビュー', 'Sheet preview')}
      viewBox={`${x0 - 30} ${y0 - 30} ${x1 - x0 + 60} ${y1 - y0 + 60}`}
      fill="none"
    >
      <g stroke="#365671">{components}</g>
      <g stroke="#13725c">
        {blocks}
        {lines}
      </g>
    </svg>
  );
}

export function SheetThumbnail({ url }: { url: string }) {
  const t = useText();
  const [preview, setPreview] = useState<Preview | null>();
  useEffect(() => {
    const abort = new AbortController();
    const timer = setTimeout(async () => {
      try {
        const r = await fetch(url, { signal: abort.signal });
        if (!r.ok) throw Error();
        const next = await r.json();
        if (!abort.signal.aborted) setPreview(next);
      } catch {
        if (!abort.signal.aborted) setPreview(null);
      }
    }, 160);
    return () => {
      clearTimeout(timer);
      abort.abort();
    };
  }, [url]);
  return preview ? (
    <Drawing data={preview} />
  ) : (
    <small>
      {preview === null
        ? t('プレビューを取得できません', 'Preview unavailable')
        : t('読み込み中…', 'Loading…')}
    </small>
  );
}
