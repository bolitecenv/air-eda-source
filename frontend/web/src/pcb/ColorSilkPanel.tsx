import { useEffect, useId, useMemo, useRef, useState } from 'react';
import type { TextLookup } from '../common/catalog';
import { copperRegionPath, type RenderSilk } from './types';
import type { usePcbController } from './usePcbController';
import {
  type ColorSilk,
  type Face,
  ink,
  standardInk,
  colorTransferLimits,
  constraints,
  lowContrast,
} from './colorSilk';
import { type Artwork } from './Artwork';
import { traceCommand } from './traceArc';
import { proof } from './silkProof';

type Controller = ReturnType<typeof usePcbController>;
export function PrintedImage({ a, color }: { a: Artwork; color: string }) {
  const clip = useId().replace(/:/g, '_');
  const d = copperRegionPath(a.regions.map(([outline, ...holes]) => ({ outline, holes })));
  if (!a.original_color || !/^data:image\/(svg\+xml|png|jpeg|webp);base64,/.test(a.source))
    return <path d={d} fill={color} fillRule="evenodd" />;
  return (
    <g>
      <clipPath id={clip}>
        <path d={d} clipRule="evenodd" />
      </clipPath>
      <g clipPath={'url(#' + clip + ')'}>
        <image
          href={a.source}
          width={a.width}
          height={a.height}
          x={-a.width / 2}
          y={-a.height / 2}
          preserveAspectRatio="none"
          transform={`translate(${a.x} ${a.y}) rotate(${a.rotation}) scale(${a.side === 'back' ? -1 : 1} 1)`}
        />
      </g>
    </g>
  );
}
function Swatch({ label, value, set }: { label: string; value: string; set: (s: string) => void }) {
  const [hex, write] = useState<string | null>(null);
  return (
    <div className="silk-swatch">
      {label}
      <input
        type="text"
        aria-label={label + ' HEX'}
        maxLength={7}
        value={hex ?? value}
        onBlur={() => write(null)}
        onChange={(e) => {
          const next = e.target.value;
          write(next);
          if (/^#[0-9a-f]{6}$/i.test(next)) set(next);
        }}
      />
      <input aria-label={label} type="color" value={value} onChange={(e) => set(e.target.value)} />
    </div>
  );
}
export function ColorSilkPanel({
  c,
  t,
  close,
  silk,
  print,
  display,
}: {
  c: Controller;
  t: TextLookup;
  close: () => void;
  silk: RenderSilk[];
  print: boolean;
  display: (v: boolean) => void;
}) {
  const initial = useRef(c.colorSilk);
  const [colors, set] = useState<ColorSilk>(c.colorSilk ?? standardInk);
  const [enabled, enable] = useState(!!c.colorSilk);
  const currentId = c.selectedPart?.componentPath ?? c.selectedPart?.componentId ?? c.selected?.id ?? '';
  const currentSide = silk.find((s) => s.partId === currentId)?.side;
  const [side, flip] = useState<Face>(currentSide ?? (c.activeLayer.includes('back') ? 'back' : 'front'));
  const [busy, wait] = useState(false),
    [error, fail] = useState('');
  const [dpi, res] = useState(300);
  const svg = useRef<SVGSVGElement>(null);

  const face = colors[side];
  const drawings = useMemo(
    () => c.drawings.filter((d) => d.layer === (side === 'front' ? 'silkscreen' : 'silkscreen_back')),
    [side, c.drawings],
  );
  const labels = useMemo(() => {
    const m = new Map<string, string>();
    c.parts.forEach((p) => m.set(p.componentPath ?? p.componentId, p.refdes));
    c.texts.forEach((a) => m.set(a.id, a.shown_text));
    const items = new Map<string, string>();
    for (const s of silk) if (s.side === side && s.partId) items.set(s.partId, m.get(s.partId) || s.partId);

    drawings.forEach((d) => items.set(d.id, d.id));
    c.artworks?.forEach((a) => {
      if (a.side === side && !a.original_color) items.set(a.id, a.name);
    });
    return items;
  }, [side, silk, drawings, c.parts, c.texts, c.artworks]);
  const [target, choose] = useState(currentId);
  const selected = labels.has(target) ? target : '';
  const [lowDpi, warn] = useState(false);
  useEffect(() => {
    warn(false);
    const images = (c.artworks ?? [])
      .filter((a) => a.side === side && a.original_color && !a.source.startsWith('data:image/svg'))
      .map((a) => {
        const i = new Image();
        i.onload = () => {
          if (Math.min(i.naturalWidth / a.width, i.naturalHeight / a.height) * 254 < 300) warn(true);
        };
        i.src = a.source;
        return i;
      });
    return () => images.forEach((i) => (i.onload = null));
  }, [c.artworks, side]);
  const points = c.boardOutline;
  const [x, y, right, bottom] = points.reduce(
    ([x, y, r, b], [u, v]) => [Math.min(u, x), Math.min(v, y), Math.max(r, u), Math.max(b, v)],
    [Infinity, Infinity, -Infinity, -Infinity],
  );
  const w = right - x,
    h = bottom - y;
  const mask = c.maskRender.find((m) => m.side === side);
  const outline = c.outlinePath || 'M' + points.join('L') + 'Z';
  const edit = (v: Partial<ColorSilk>) => set({ ...colors, ...v });
  const art = c.artworks ?? [];
  async function apply() {
    wait(true);
    fail('');
    try {
      const current = await c.persistCurrentBoard();
      const post = async (body: object) => {
        const r = await fetch('/api/v1/projects/' + encodeURIComponent(c.projectId) + '/board/artwork', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(body),
        });
        if (!r.ok) throw Error(t('silk.retry'));
        return r.json();
      };
      const check = await post({ action: 'check' });
      const canonical = (v?: ColorSilk | null) =>
        JSON.stringify(v ?? null, (_, value) =>
          value && typeof value === 'object'
            ? Object.fromEntries(Object.entries(value).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)))
            : value,
        );
      if (
        canonical(check.color_silk) !== canonical(current.color_silk) ||
        canonical(initial.current) !== canonical(current.color_silk)
      )
        throw Error(t('silk.retry'));
      const result = await post({
        action: 'color',
        expected_revision: check.revision,
        artwork: enabled ? colors : null,
      });
      c.applyServerBoard(result.board, t('silk.saved'));
      display(!c.colorSilk || print);
      close();
    } catch (e) {
      fail(String(e));
    } finally {
      wait(false);
    }
  }
  async function download(format: 'svg' | 'pdf' | 'png') {
    if (!svg.current) return;
    wait(true);
    fail('');
    try {
      const file = await proof(svg.current, format, dpi);
      const a = document.createElement('a');
      a.href = URL.createObjectURL(file);
      a.download = 'proof-' + side + '-' + dpi + 'dpi.' + format;
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 30000);
    } catch {
      fail(t('silk.limit'));
    } finally {
      wait(false);
    }
  }
  const problems = [
    ...new Set([
      ...constraints(colors, c.layerCount),
      ...colorTransferLimits(c.layerCount, c.vias, c.designRules.config?.via_in_pad_plan),
    ]),
  ];
  if (
    [...labels.keys()].some((key) => lowContrast(ink(colors, side, key), face.base)) &&
    !problems.includes('silk.contrast')
  )
    problems.push('silk.contrast');
  const blocked = !enabled && art.some((a) => a.original_color);
  const ready = w > 0 && h > 0 && mask;
  return (
    <aside
      className="pcb-art-panel silk-panel"
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === 'Escape' && !busy) close();
      }}
    >
      <header>
        <strong>{t('silk.title')}</strong>
        <button disabled={busy} onClick={close}>
          ×
        </button>
      </header>
      <label>
        {t('silk.enable')}
        <input type="checkbox" checked={enabled} onChange={(e) => enable(e.target.checked)} />
      </label>
      {enabled && (
        <>
          <div className="art-pair">
            {(['front', 'back'] as const).map((s) => (
              <button key={s} aria-pressed={s === side} onClick={() => flip(s)}>
                {t(s === 'front' ? 'silk.front' : 'silk.back')}
              </button>
            ))}
          </div>
          {ready && (
            <PrintFace
              svgRef={svg}
              label={t('silk.proof')}
              side={side}
              colors={colors}
              mask={mask}
              outline={outline}
              bounds={[x, y, w, h]}
              art={art}
              silk={silk}
              drawings={drawings}
            />
          )}
          <Swatch
            label={t('silk.base')}
            value={face.base}
            set={(base) => edit({ [side]: { ...face, base } })}
          />
          <Swatch
            label={t('silk.default')}
            value={face.ink}
            set={(ink) => edit({ [side]: { ...face, ink } })}
          />
          <select aria-label={t('silk.object')} value={selected} onChange={(e) => choose(e.target.value)}>
            <option value="">{t('silk.object')}</option>
            {[...labels].map(([key, label]) => (
              <option key={key} value={key}>
                {label} {Object.prototype.hasOwnProperty.call(colors.overrides, key) ? '●' : ''}
              </option>
            ))}
          </select>
          {selected && (
            <>
              <Swatch
                label={t('silk.ink')}
                value={ink(colors, side, selected)}
                set={(v) => edit({ overrides: { ...colors.overrides, [selected]: v } })}
              />
              <button
                onClick={() => {
                  const overrides = { ...colors.overrides };
                  delete overrides[selected];
                  edit({ overrides });
                }}
              >
                {t('silk.reset')}
              </button>
            </>
          )}
          {c.colorSilk && (
            <label>
              {t('silk.display')}
              <input type="checkbox" checked={print} onChange={(e) => display(e.target.checked)} />
            </label>
          )}
          <strong>JLCPCB · {c.layerCount}L</strong>
          {(['mask', 'finish', 'outer_oz'] as const).map((k) => (
            <label key={k}>
              {k === 'mask' ? t('silk.white') : k === 'finish' ? 'ENIG' : '1 oz'}
              <input
                type="checkbox"
                checked={
                  k === 'mask'
                    ? colors.mask === 'white'
                    : k === 'finish'
                      ? colors.finish === 'enig'
                      : colors.outer_oz === 1
                }
                onChange={(e) =>
                  edit({
                    [k]: e.target.checked
                      ? k === 'mask'
                        ? 'white'
                        : k === 'finish'
                          ? 'enig'
                          : 1
                      : k === 'outer_oz'
                        ? 0
                        : 'unknown',
                  })
                }
              />
            </label>
          ))}
          <div className="silk-notice">
            {problems.map((key) => (
              <div key={key}>{t(key)}</div>
            ))}
            {lowDpi && <div>{t('silk.dpi')}</div>}
            {t('silk.hold')}
          </div>
          <label>
            {t('silk.proof')}
            <select value={dpi} onChange={(e) => res(+e.target.value)}>
              {[150, 300, 600, 1200].map((d) => (
                <option key={d} value={d}>
                  {d} dpi
                </option>
              ))}
            </select>
          </label>
          <div className="silk-files">
            {(['svg', 'png', 'pdf'] as const).map((f) => (
              <button key={f} disabled={busy || !ready} onClick={() => void download(f)}>
                {f.toUpperCase()}
              </button>
            ))}
          </div>
        </>
      )}
      {blocked && <div role="alert">{t('silk.convert')}</div>}
      {error && <div role="alert">{error}</div>}
      <button className="silk-save" onClick={() => void apply()} disabled={busy || blocked}>
        {t('silk.apply')}
      </button>
    </aside>
  );
}

export function PrintFace({
  svgRef,
  label,
  side,
  colors,
  mask,
  outline,
  bounds,
  art,
  silk,
  drawings,
}: {
  svgRef?: React.Ref<SVGSVGElement>;
  label?: string;
  side: Face;
  colors: ColorSilk;
  mask: import('./types').RenderMask;
  outline: string;
  bounds: number[];
  art: Artwork[];
  silk: RenderSilk[];
  drawings: Controller['drawings'];
}) {
  const id = useId().replace(/:/g, '_');
  const [x, y, w, h] = bounds,
    right = x + w,
    face = colors[side];
  return (
    <svg
      ref={svgRef}
      xmlns="http://www.w3.org/2000/svg"
      width={w / 10 + 'mm'}
      height={h / 10 + 'mm'}
      viewBox={[x, y, w, h].join(' ')}
      aria-label={label}
    >
      <defs>
        <mask id={id} maskUnits="userSpaceOnUse" x={x} y={y} width={w} height={h}>
          <path d={outline} fill="white" fillRule="evenodd" />
          {mask.regions?.length ? (
            <path d={copperRegionPath(mask.regions)} fill="black" fillRule="evenodd" />
          ) : (
            mask.openings.map((o, i) =>
              o.kind === 'rect' ? (
                <rect key={i} x={o.x} y={o.y} width={o.w} height={o.h} />
              ) : o.kind === 'disc' ? (
                <circle key={i} cx={o.x} cy={o.y} r={o.r} />
              ) : (
                <polygon key={i} points={o.points.join(' ')} />
              ),
            )
          )}
        </mask>
      </defs>
      <g
        transform={side === 'back' ? `translate(${x + right} 0) scale(-1 1)` : undefined}
        mask={'url(#' + id + ')'}
      >
        <rect x={x} y={y} width={w} height={h} fill={face.base} />
        {art
          .filter((a) => a.side === side)
          .map((a) => (
            <PrintedImage key={a.id} a={a} color={ink(colors, side, a.id)} />
          ))}
        <g fill="none" strokeLinecap="round" strokeLinejoin="round">
          {silk.map(
            (s, i) =>
              s.side === side &&
              !drawings.some((d) => d.id === s.partId) && (
                <polyline
                  key={i}
                  points={s.points.join(' ')}
                  strokeWidth={s.width}
                  stroke={ink(colors, side, s.partId)}
                />
              ),
          )}
          {drawings.map((d) => (
            <path key={d.id} d={traceCommand(d)} strokeWidth={d.width} stroke={ink(colors, side, d.id)} />
          ))}
        </g>
      </g>
    </svg>
  );
}
