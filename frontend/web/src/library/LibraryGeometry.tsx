import { useEffect, useState } from 'react';
import { librarySymbolGraphic } from '../schematic/librarySymbol';
import { renderSymbolGhost } from '../schematic/symbolGraphics';
import { officialBytes, validStep, type OfficialStep } from '../pcb/rendering/officialStep';
import { jsonRequest, workspaceApi } from '../project/workspaceApi';
import type { Definition } from './managedCatalog';

export function LibraryGeometry({
  symbol,
  fp,
  hosted,
}: {
  symbol?: Definition;
  fp?: Definition;
  hosted: boolean;
}) {
  const [status, setStatus] = useState('');
  useEffect(() => {
    let live = true;
    setStatus('');
    if (fp)
      void (async () => {
        const pin: OfficialStep | null =
          fp.official_3d ??
          (hosted
            ? await workspaceApi(
                '/api/v1/footprints/geometry?official_model_only=true&ref=' +
                  encodeURIComponent(fp.ref || fp.name),
              )
            : await workspaceApi('/api/v1/local-library/official-model', jsonRequest('POST', fp)));
        if (!live) return;
        if (pin && validStep(pin)) {
          const local = await officialBytes(pin, false);
          if (live) setStatus(local ? 'この端末で利用可能' : '公式モデルあり · 未取得');
        } else setStatus(fp.model_3d ? 'モデル参照あり' : '公式モデル未登録');
      })().catch(() => {
        if (live) setStatus('取得状態を確認できません');
      });
    return () => {
      live = false;
    };
  }, [fp, hosted]);
  const graphic =
    symbol &&
    librarySymbolGraphic(
      symbol.id,
      symbol.symbol?.pins?.length
        ? symbol
        : { ...symbol, symbol: { ...symbol.symbol, ...symbol.symbol?.units?.[0] } },
    );
  return (
    <>
      <div className="lm-drawings">
        {symbol && (
          <figure>
            <figcaption>シンボル</figcaption>
            {graphic ? (
              <svg viewBox="0 0 160 100" aria-label="シンボル形状">
                {renderSymbolGhost(graphic, 80, 50, 74)}
              </svg>
            ) : (
              <p>形状未登録</p>
            )}
          </figure>
        )}
        <figure>
          <figcaption>フットプリント</figcaption>
          {fp ? (
            <svg
              aria-label="フットプリント形状"
              viewBox={[-5, -5, (fp.width || 1) + 10, (fp.height || 1) + 10].join(' ')}
            >
              {fp.body && (
                <rect
                  {...{ x: fp.body.x, y: fp.body.y, width: fp.body.width, height: fp.body.height }}
                  fill="none"
                  stroke="#82968b"
                  strokeWidth=".6"
                />
              )}
              {(fp.silk ?? []).map((s: any, i: number) => (
                <polyline
                  key={i}
                  points={s.points?.map((p: number[]) => p.join(',')).join(' ')}
                  fill="none"
                  stroke="#e6dfc7"
                  strokeWidth={s.width || 1}
                />
              ))}
              {(fp.pads ?? []).map((p: any, i: number) => (
                <g
                  key={i}
                  transform={`translate(${p.x + p.width / 2} ${p.y + p.height / 2}) rotate(${p.angle || 0})`}
                >
                  {p.shape === 'circle' ? (
                    <ellipse rx={p.width / 2} ry={p.height / 2} fill="#e1b879" />
                  ) : (
                    <rect
                      x={-p.width / 2}
                      y={-p.height / 2}
                      width={p.width}
                      height={p.height}
                      rx={
                        p.shape === 'oval'
                          ? Math.min(p.width, p.height) / 2
                          : Math.min(p.width, p.height) * (p.roundrect_rratio || 0)
                      }
                      fill="#e1b879"
                    />
                  )}
                  {p.hole_diameter > 0 && <circle r={p.hole_diameter / 2} fill="#293631" />}
                </g>
              ))}
            </svg>
          ) : (
            <p>フットプリント未割り当て</p>
          )}
        </figure>
      </div>
      {status && <small className="lm-model">3Dモデル · {status}</small>}
    </>
  );
}
