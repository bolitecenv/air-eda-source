import { type TextLookup } from '../common/catalog';
import { useEffect, useMemo, useRef, useState, type PointerEvent as Pointer } from 'react';
import type { usePcbController } from './usePcbController';
import { type RenderPour, type PcbLayerId, copperRegionPath } from './types';
import { layerColor } from './pcbHelpers';
import { PrintedImage } from './ColorSilkPanel';
import { CopperPlane } from './rendering/CopperPlane';
import { pourInstances } from './rendering/surfaceInstances';
import './artwork.css';

type Regions = [number, number][][][];
export type Artwork = {
  id: string;
  name: string;
  side: 'front' | 'back';
  original_color?: boolean;
  source: string;
  x: number;
  y: number;
  width: number;
  height: number;
  rotation: number;
  invert: boolean;
  threshold: number;
  smooth: number;
  locked: boolean;
  correct: boolean;
  regions: Regions;
};
type Controller = ReturnType<typeof usePcbController>;
type Preview = {
  revision: string;
  regions: Regions;
  before: Regions;
  errors: string[];
  possible_overlaps: number;
  after_mm2: number;
  before_mm2: number;
  outside_mm2: number;
  min_width_mm: number;
  aspect: number;
};
const pose = ({ x, y, width, height, rotation }: Artwork) => ({ x, y, width, height, rotation });
const samePose = (a: Artwork, b: Artwork) =>
  a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height && a.rotation === b.rotation;
const settings = ({ regions: _r, id: _i, ...rest }: Artwork) => rest;
const layer = (a: Artwork): PcbLayerId => (a.side === 'back' ? 'silkscreen_back' : 'silkscreen');
const rings = (s: Regions) => s.map(([outline, ...holes]) => ({ outline, holes }));
const path = (s: Regions) => copperRegionPath(rings(s));
const deg = (a: number) => (a * Math.PI) / 180;
const accept = 'image/svg+xml,image/png,image/jpeg,image/webp';
const blank: Artwork = {
  id: '',
  name: '',
  source: '',
  side: 'front',
  width: 150,
  height: 150,
  x: 0,
  y: 0,
  rotation: 0,
  threshold: 128,
  invert: false,
  smooth: 0.25,
  correct: true,
  locked: false,
  regions: [],
};

function Dimension({ value, step, change }: { value: number; step: number; change: (v: number) => void }) {
  const [input, edit] = useState<string | null>(null);
  return (
    <input
      type="number"
      step={step}
      value={input ?? +value.toFixed(4)}
      onChange={(e) => {
        edit(e.target.value);
        if (Number.isFinite(e.target.valueAsNumber)) change(e.target.valueAsNumber);
      }}
      onBlur={() => edit(null)}
      onKeyDown={(e) => {
        if (e.key === 'Enter') e.currentTarget.blur();
      }}
    />
  );
}
export function useArtwork(c: Controller, readOnly: boolean, t: TextLookup) {
  const [open, setOpen] = useState(false),
    [pending, set] = useState<Artwork | null>(null);
  const [selected, select] = useState<string>();
  const [saving, save] = useState(false);
  const saved = c.artworks?.find((item) => item.id === selected);
  const draft = pending ?? saved ?? null;
  const drag = useRef<{ mode: string; x: number; y: number; a: Artwork; next?: Artwork; pointer: number } | null>(
    null,
  );
  const lastClick = useRef<{ id: string; time: number } | null>(null);
  const [preview, show] = useState<{ for: Artwork; data: Preview } | null>(null);
  const [error, fail] = useState(''),
    [busy, wait] = useState(false),
    [ratio, link] = useState(true);
  const [before, compare] = useState(false);
  const file = useRef<HTMLInputElement>(null);
  const seq = useRef(0);
  const api = async (body: object, signal?: AbortSignal) => {
    const r = await fetch('/api/v1/projects/' + encodeURIComponent(c.projectId) + '/board/artwork', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      signal,
    });
    if (!r.ok) {
      const message = await r.text();
      let detail;
      try {
        detail = JSON.parse(message).error;
      } catch {}
      throw Error(detail || message || r.statusText);
    }
    return r.json();
  };
  const close = () => {
    seq.current++;
    drag.current = null;
    lastClick.current = null;
    select(undefined);
    setOpen(false);
    set(null);
    show(null);
    fail('');
    compare(false);
  };
  useEffect(() => {
    close();
  }, [c.projectId]);
  useEffect(() => {
    if (
      !open &&
      !saving &&
      selected &&
      (c.activeTool !== 'move' || !saved || !c.selectionFilter.graphics || !c.visibleLayers.has(layer(saved)))
    )
      close();
  }, [c.activeTool, selected, saved, open, saving, c.selectionFilter.graphics, c.visibleLayers]);
  const begin = (a: Artwork | null, properties = true) => {
    if (saving || busy) return;
    seq.current++;
    c.cancelPending();
    c.selectItems([]);
    c.setActiveTool('move');
    select(a?.id);
    setOpen(properties);
    set(properties ? a : null);
    show(null);
    fail('');
    compare(false);
  };
  function patch(v: Partial<Artwork>) {
    if (draft) set({ ...draft, ...v });
  }
  async function load(f: File) {
    if (readOnly || busy || saving) return;
    begin(null);
    const id = ++seq.current;
    if (!accept.split(',').includes(f.type) || f.size > 3 * 1024 * 1024) {
      fail('SVG / PNG / JPEG / WebP · max 3 MiB');
      return;
    }
    wait(true);
    try {
      const source = await new Promise<string>((resolve, reject) => {
        const fr = new FileReader();
        fr.onload = () => resolve(String(fr.result));
        fr.onerror = () => reject(Error('Read failed'));
        fr.readAsDataURL(f);
      });
      await c.persistCurrentBoard();
      const side = c.activeLayer.endsWith('_back') || c.activeLayer === 'back_copper' ? 'back' : 'front';
      const opts = { original_color: !!c.colorSilk, source, name: f.name, side, width: 150 };
      let r;
      try {
        r = await api({ action: 'preview', artwork: opts });
      } catch (e) {
        if (!String(e).includes('No ink')) throw e;
        r = await api({ action: 'preview', artwork: { ...opts, invert: true } });
        Object.assign(opts, { invert: true });
      }
      if (id !== seq.current) return;
      const a = { ...blank, ...opts, x: r.x, y: r.y, height: r.height } as Artwork;
      set(a);
      show({ for: a, data: r });
    } catch (e) {
      if (id === seq.current) fail(String(e));
    } finally {
      wait(false);
    }
  }
  useEffect(() => {
    if (readOnly) return;
    const paste = (e: ClipboardEvent) => {
      if ((e.target as Element)?.closest('input,textarea,[contenteditable=true]')) return;
      const f = Array.from(e.clipboardData?.files ?? []).find((f) => f.type.startsWith('image/'));
      if (f) {
        e.preventDefault();
        void load(f);
      }
    };
    window.addEventListener('paste', paste);
    return () => window.removeEventListener('paste', paste);
  });
  useEffect(() => {
    if (!draft || !open || saving || drag.current) return;
    const controller = new AbortController();
    fail('');
    const timer = setTimeout(() => {
      void api({ action: 'preview', id: draft.id || undefined, artwork: settings(draft) }, controller.signal)
        .then((data) => {
          if (!controller.signal.aborted) show({ for: draft, data });
        })
        .catch((e) => {
          if (!controller.signal.aborted) fail(String(e));
        });
    }, 200);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [draft, c.boardRevision, open, saving]);
  const valid = preview?.for === draft && !!draft;
  async function run(action: string) {
    if (!draft || busy) return;
    wait(true);
    fail('');
    try {
      await c.persistCurrentBoard();
      if (action === 'find') {
        const p = await api({ action, artwork: settings(draft), id: draft.id || undefined });
        patch({ x: p.x, y: p.y });
        return;
      }
      const rev = valid ? preview!.data.revision : (await api({ action: 'check' })).revision;
      const result = await api({
        action,
        id: draft.id || undefined,
        expected_revision: rev,
        artwork: settings(draft),
      });
      c.applyServerBoard(result.board, t('ui.artwork_updated'));
      if (!c.visibleLayers.has(layer(draft)) && action !== 'remove') c.toggleLayer(layer(draft));
      close();
    } catch (e) {
      fail(String(e));
      show(null);
    } finally {
      wait(false);
    }
  }

  // One revision-guarded write per completed gesture. Never replay the
  // source or unrelated properties from a stale selection.
  async function commitGesture(original: Artwork, next: Artwork) {
    const token = seq.current;
    save(true);
    wait(true);
    fail('');
    try {
      await c.persistCurrentBoard();
      const snapshot = await api({ action: 'check', compact: true });
      if (token !== seq.current) return;
      const current = snapshot.items.find((item: Artwork) => item.id === next.id);
      const base = saved ?? original;
      if (!current || current.locked || current.side !== base.side || !samePose(current, base))
        throw Error(t('ui.artwork_changed_select_it_again'));
      const result = await api({
        action: 'update',
        id: next.id,
        expected_revision: snapshot.revision,
        artwork: pose(next),
      });
      if (token !== seq.current) return;
      c.applyServerBoard(result.board, null);
      set(open ? next : null);
    } catch (e) {
      if (token !== seq.current) return;
      set(open ? original : null);
      fail(t('ui.could_not_save_artwork') + String(e));
    } finally {
      save(false);
      wait(false);
    }
  }
  const cancelDrag = () => {
    if (!drag.current) return;
    set(open ? drag.current.a : null);
    drag.current = null;
  };

  // Keep the capture target mounted when a saved image becomes a draft.
  // The visible image can be on a separate WebGL canvas behind the editor.
  const hitPaths = useMemo(
    () => c.artworks?.filter((a) => c.visibleLayers.has(layer(a))).map((a) => ({ a, d: path(a.regions) })),
    [c.artworks, c.visibleLayers],
  );
  useEffect(() => {
    if (!open && !selected) return;
    const cancel = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !busy) {
        drag.current = null;
        close();
      }
    };
    window.addEventListener('keydown', cancel);
    return () => window.removeEventListener('keydown', cancel);
  }, [open, busy, selected]);
  function handles(scale: number) {
    if (readOnly || c.activeTool !== 'move') return null;
    const a = draft;
    const xy = (e: Pointer<SVGElement>) =>
      new DOMPoint(e.clientX, e.clientY).matrixTransform(
        e.currentTarget.ownerSVGElement!.getScreenCTM()!.inverse(),
      );
    const start = (mode: string, item: Artwork) => (e: Pointer<SVGElement>) => {
      if (e.button !== 0 || !e.isPrimary) return;
      e.stopPropagation();
      e.preventDefault();
      if (busy) return;
      if (!a || a.id !== item.id) begin(item, false);
      const click = lastClick.current;
      lastClick.current = null;
      if (!open && mode === 'move' && click?.id === item.id && e.timeStamp - click.time < 400) {
        begin(item);
        return;
      }
      if (mode === 'move') lastClick.current = { id: item.id, time: e.timeStamp };
      if (item.locked || c.artworks?.find((saved) => saved.id === item.id)?.locked) return;
      const { x, y } = xy(e);
      drag.current = { mode, x, y, a: item, pointer: e.pointerId };
      e.currentTarget.closest('g[data-art-interaction]')?.setPointerCapture(e.pointerId);
    };
    const move = (e: Pointer<SVGGElement>) => {
      const d = drag.current;
      if (!d || e.pointerId !== d.pointer) return;
      const p = xy(e),
        o = d.a,
        x = p.x - o.x,
        y = p.y - o.y,
        angle = deg(o.rotation);
      if (!d.next && Math.hypot(p.x - d.x, p.y - d.y) < 2 * scale) return;
      lastClick.current = null;
      const w = Math.max(1, 2 * Math.abs(x * Math.cos(angle) + y * Math.sin(angle)));
      d.next =
        d.mode === 'move'
          ? { ...o, x: o.x + p.x - d.x, y: o.y + p.y - d.y }
          : d.mode === 'rotate'
            ? { ...o, rotation: Math.round((Math.atan2(x, -y) * 180) / Math.PI) }
            : {
                ...o,
                width: w,
                height: ratio
                  ? (w * o.height) / o.width
                  : Math.max(1, 2 * Math.abs(y * Math.cos(angle) - x * Math.sin(angle))),
              };
      set(d.next);
    };
    const finish = (e: Pointer<SVGGElement>) => {
      const d = drag.current;
      if (!d || d.pointer !== e.pointerId) return;
      move(e);
      drag.current = null;
      if (!d.next || !d.a.id) return;
      if (samePose(d.next, d.a)) {
        set(open ? d.a : null);
        return;
      }
      void commitGesture(d.a, d.next);
    };
    const last = preview?.for ?? c.artworks?.find((item) => item.id === a?.id);
    return (
      <g
        data-art-interaction=""
        onMouseDown={(e) => {
          if (e.button === 0) e.stopPropagation();
        }}
        onDoubleClick={(e) => e.stopPropagation()}
        onPointerMove={move}
        onPointerUp={finish}
        onPointerCancel={cancelDrag}
        onLostPointerCapture={cancelDrag}
        onContextMenu={(e) => {
          if (a && !open) {
            e.preventDefault();
            e.stopPropagation();
            begin(a);
          }
        }}
      >
        {(!a || !open) &&
          c.selectionFilter.graphics &&
          !busy &&
          hitPaths
            ?.filter(({ a: item }) => item.id !== a?.id)
            .map(({ a: item, d }) => (
              <path
                key={item.id}
                className="pcb-art-hit"
                data-art-id={item.id}
                fill="transparent"
                fillRule="evenodd"
                pointerEvents="fill"
                d={d}
                onPointerDown={start('move', item)}
              >
                <title>{item.name}</title>
              </path>
            ))}
        {a && (
          <g transform={`translate(${a.x} ${a.y}) rotate(${a.rotation})`}>
            {last && (
              <g pointerEvents="none" transform={`scale(${a.width / last.width} ${a.height / last.height}) rotate(${-last.rotation}) translate(${-last.x} ${-last.y})`}>
                <PrintedImage a={{...last,regions:preview ? (before ? preview.data.before : preview.data.regions) : last.regions}} color="#fff"/>
              </g>
            )}
            <rect
              x={-a.width / 2}
              y={-a.height / 2}
              width={a.width}
              height={a.height}
              fill="#47ceb517"
              stroke="#64e9d4"
              strokeWidth={scale * 1.5}
              className={a.locked ? 'art-locked' : 'art-move'}
              onPointerDown={start('move', a)}
            />
            {!a.locked && (
              <>
                <path d={`M0 ${-a.height / 2}v${-22 * scale}`} stroke="#64e9d4" strokeWidth={scale} />
                <circle
                  cy={-a.height / 2 - 22 * scale}
                  r={6 * scale}
                  fill="#64e9d4"
                  className="art-rotate"
                  onPointerDown={start('rotate', a)}
                />
                {[-1, 1].flatMap((i) =>
                  [-1, 1].map((j) => (
                    <circle
                      key={i + ':' + j}
                      cx={(i * a.width) / 2}
                      cy={(j * a.height) / 2}
                      r={5 * scale}
                      className={i === j ? 'art-nwse' : 'art-nesw'}
                      fill="#64e9d4"
                      onPointerDown={start('size', a)}
                    />
                  )),
                )}
              </>
            )}
          </g>
        )}
      </g>
    );
  }
  const data = valid ? preview?.data : undefined;
  const number = (key: 'width' | 'height' | 'x' | 'y' | 'rotation', label: string) => {
    if (!draft) return null;
    const unit = key === 'rotation' ? 1 : 10;
    return (
      <label>
        {label}
        <Dimension
          key={draft.id + key}
          step={unit === 1 ? 1 : 0.1}
          value={draft[key] / unit}
          change={(value) => {
            const v = value * unit;
            if (!Number.isFinite(v)) return;
            if (key === 'width' || key === 'height') {
              if (v <= 0) return;
              patch(
                ratio
                  ? { width: (draft.width * v) / draft[key], height: (draft.height * v) / draft[key] }
                  : { [key]: v },
              );
            } else patch({ [key]: v });
          }}
        />
      </label>
    );
  };
  const panel =
    !open && error ? (
      <div className="art-save-error" role="alert" onClick={() => fail('')}>
        {error}
      </div>
    ) : (
      !readOnly &&
      open && (
        <aside
          className="pcb-art-panel"
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === 'Escape' && !busy) close();
          }}
        >
          <header>
            <strong>{draft?.id ? t('ui.silk_artwork_properties') : t('ui.silk_artwork')}</strong>
            <button disabled={busy} onClick={close}>
              ×
            </button>
          </header>
          <input
            hidden
            type="file"
            ref={file}
            accept={accept}
            onChange={(e) => {
              const f = e.target.files?.[0];
              if (f) void load(f);
              e.target.value = '';
            }}
          />
          <button className="art-file" disabled={busy} onClick={() => file.current?.click()}>
            ＋ {t('ui.add_image')} · SVG PNG JPG WebP
          </button>
          {c.artworks?.map((a) => (
            <button disabled={busy} key={a.id} onClick={() => begin(a)}>
              {a.side === 'back' ? 'B' : 'F'}.SilkS · {a.name}
              {a.locked ? ' 🔒' : ''}
            </button>
          ))}
          {draft && (
            <>
              <div className="art-preview">
                {valid && preview && (
                  <svg
                    viewBox={`${preview.for.x - preview.for.width / 2} ${preview.for.y - preview.for.height / 2} ${preview.for.width} ${preview.for.height}`}
                  >
                    {draft.original_color ? <g transform={`translate(${draft.x} ${draft.y}) scale(${draft.side==='back'?-1:1} 1) rotate(${-draft.rotation}) translate(${-draft.x} ${-draft.y})`}>
                      <PrintedImage a={{...draft,regions:before?preview.data.before:preview.data.regions}} color="#fff"/>
                    </g> : <path
                      fill="#fff"
                      fillRule="evenodd"
                      d={path(before ? preview.data.before : preview.data.regions)}
                      transform={`translate(${preview.for.x} ${preview.for.y}) scale(${preview.for.side === 'back' ? -1 : 1} 1) rotate(${-preview.for.rotation}) translate(${-preview.for.x} ${-preview.for.y})`}
                    />}
                  </svg>
                )}
              </div>
              <div className="art-pair">
                <button aria-pressed={!before} onClick={() => compare(false)}>
                  {t('ui.print')}
                </button>
                <button aria-pressed={before} onClick={() => compare(true)}>
                  {t('ui.original')}
                </button>
              </div>
              <fieldset disabled={busy || draft.locked || c.artworks?.find((a) => a.id === draft.id)?.locked}>
                <div className="art-pair">
                  {(['front', 'back'] as const).map((s) => (
                    <button key={s} aria-pressed={draft.side === s} onClick={() => patch({ side: s })}>
                      {s === 'front' ? t('ui.front') : t('ui.back')}
                    </button>
                  ))}
                </div>
                <div className="art-pair">
                  {number('width', t('ui.width_mm_2'))}
                  {number('height', t('ui.height_mm_2'))}
                  {number('x', 'X mm')}
                  {number('y', 'Y mm')}
                  {number('rotation', t('ui.rotate'))}
                  <button onClick={() => void run('find')}>{t('ui.find_space')}</button>
                </div>
                <label>
                  <input type="checkbox" checked={ratio} onChange={() => link(!ratio)} />
                  {t('ui.lock_ratio')}
                </label>
                {c.colorSilk && <label><input type="checkbox" checked={!!draft.original_color} onChange={e=>patch({original_color:e.target.checked})}/>{t('silk.original')}</label>}
                {!draft.original_color && <><label>
                  <input
                    type="checkbox"
                    checked={draft.invert}
                    onChange={() => patch({ invert: !draft.invert })}
                  />
                  {t('ui.invert')}
                </label>
                <label>
                  {t('ui.threshold')}{' '}
                  <input
                    type="range"
                    min="0"
                    max="255"
                    value={draft.threshold}
                    onChange={(e) => patch({ threshold: +e.target.value })}
                  />
                  {draft.threshold}
                </label></>}
                <label>
                  {t('ui.smooth')}{' '}
                  <input
                    type="range"
                    min="0"
                    max="1"
                    step=".05"
                    value={draft.smooth}
                    onChange={(e) => patch({ smooth: +e.target.value })}
                  />
                </label>
                <label>
                  <input
                    type="checkbox"
                    checked={draft.correct}
                    onChange={() => patch({ correct: !draft.correct })}
                  />
                  {t('ui.correct_for_manufacturing')}
                </label>
              </fieldset>
              <label>
                <input
                  type="checkbox"
                  disabled={busy}
                  checked={draft.locked}
                  onChange={() => patch({ locked: !draft.locked })}
                />
                {t('ui.locked')}
              </label>
              {data && (
                <small>
                  {data.min_width_mm} mm min · {data.before_mm2.toFixed(2)} → {data.after_mm2.toFixed(2)} mm²
                  {!!data.possible_overlaps && (
                    <p>{t('ui.check_for_overlapping_legends')}</p>
                  )}
                  {data.errors.map((x) => (
                    <p key={x}>{x}</p>
                  ))}
                </small>
              )}
              <footer>
                {draft.id && (
                  <>
                    <button
                      disabled={busy || draft.locked || c.artworks?.find((item) => item.id === draft.id)?.locked}
                      onClick={() => void run('remove')}
                    >
                      {t('ui.delete')}
                    </button>
                    <button
                      disabled={busy}
                      onClick={() => patch({ id: '', locked: false, x: draft.x + 10, y: draft.y + 10 })}
                    >
                      {t('ui.copy')}
                    </button>
                  </>
                )}
                <button
                  className="art-apply"
                  disabled={
                    busy ||
                    (draft.locked && !!c.artworks?.find((item) => item.id === draft.id)?.locked) ||
                    !valid ||
                    !!data?.errors.length ||
                    !!error
                  }
                  onClick={() => void run(draft.id ? 'update' : 'import')}
                >
                  {draft.id ? t('ui.apply_settings') : t('ui.place')}
                </button>
              </footer>
            </>
          )}
          {error && <p role="alert">{error}</p>}
          {busy && <small>…</small>}
        </aside>
      )
    );
  return {
    panel,
    handles,
    open,
    begin,
    load,
    draft,
    saving,
    deselect: () => {
      if (selected && !open && !busy) close();
    },
    properties:
      saved && !open ? (
        <button disabled={busy} onClick={() => begin(saved)}>
          {t('ui.silk_artwork_properties')}
        </button>
      ) : null,
  };
}

export function ArtworkLayer({
  items,
  visible,
  focus,
  gpu,
}: {
  items: Artwork[];
  visible: Set<PcbLayerId>;
  focus: string | null;
  gpu: boolean;
}) {
  const planes = useMemo(
    () =>
      items
        .filter((a) => visible.has(layer(a)))
        .map((a): RenderPour => ({
          id: a.id,
          layer: layer(a),
          regions: rings(a.regions),
          outline: [],
          net: '',
          edgeClearance: 0,
          spokes: [],
          knockouts: [],
        })),
    [items, visible],
  );
  const batch = useMemo(
    () => (gpu && planes.length ? pourInstances(planes, null, focus) : null),
    [gpu, planes, focus],
  );
  if (batch) return <CopperPlane kind="pours" data={batch} />;
  return (
    <>
      {planes.map((a) => (
        <path
          pointerEvents="none"
          key={a.id}
          d={copperRegionPath(a.regions!)}
          fillRule="evenodd"
          fill={layerColor(a.layer)}
          opacity={focus && a.layer !== focus ? 0.16 : 1}
        />
      ))}
    </>
  );
}
