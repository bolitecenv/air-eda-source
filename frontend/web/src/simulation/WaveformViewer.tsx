import { useText } from '../common/language';
import { useLabel } from '../common/labels';
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type MouseEvent } from 'react';
import { formatSi, type ProcessedResult, type Trace } from './simulationModel';
import { decadeTicks, decimate, nearestIndex, niceTicks, paddedRange } from './waveformMath';

/// Categorical series slots (validated for the dark workbench surface). A
/// trace keeps its slot while selected; more than eight are not offered.
export const SERIES_SLOTS = 8;
const CHART_HEIGHT = 170;
const MARGIN = { left: 58, right: 84, top: 10, bottom: 26 };

type Group = { id: Trace['quantity']; title: string; unit: string };

function groupOf(trace: Trace, ac: boolean, labelText: ReturnType<typeof useLabel>): Group {
  if (trace.quantity === 'phase') return { id: 'phase', title: labelText('uiPhase'), unit: '°' };
  if (trace.quantity === 'current') return { id: 'current', title: ac ? labelText('uiCurrentMagnitude') : labelText('uiCurrent'), unit: ac ? 'dB' : 'A' };
  return { id: 'voltage', title: ac ? labelText('uiVoltageMagnitude') : labelText('uiVoltage'), unit: ac ? 'dB' : 'V' };
}

function formatValue(value: number, unit: string) {
  if (!Number.isFinite(value)) return '—';
  if (unit === 'dB' || unit === '°') return `${value.toFixed(2)} ${unit}`;
  return formatSi(value, unit);
}

/// Start with the circuit's response: undriven node voltages first, then one
/// stimulus so the response can be read against its cause.
function defaultSelection(processed: ProcessedResult): string[] {
  const voltages = processed.traces.filter((t) => t.quantity === 'voltage');
  const response = voltages.filter((t) => !t.driven);
  // The stimulus worth showing is the one that moves (a pulse), not a rail.
  // A loop, not Math.max(...values): a long transient would overflow the
  // argument limit.
  const span = (t: Trace) => {
    let lo = Infinity;
    let hi = -Infinity;
    for (const v of t.values) { if (v < lo) lo = v; if (v > hi) hi = v; }
    return hi - lo;
  };
  const stimulus = voltages.filter((t) => t.driven).sort((a, b) => span(b) - span(a));
  const picked = [...response.slice(0, 3), ...stimulus.slice(0, 1)];
  return (picked.length > 0 ? picked : processed.traces.slice(0, 3)).map((t) => t.key);
}

/// Spread end labels vertically so they never overlap (12 px apart).
function spreadLabels(items: Array<{ key: string; y: number }>, top: number, bottom: number) {
  const sorted = [...items].sort((a, b) => a.y - b.y);
  for (let i = 1; i < sorted.length; i++) sorted[i].y = Math.max(sorted[i].y, sorted[i - 1].y + 12);
  const overflow = sorted.length > 0 ? sorted[sorted.length - 1].y - bottom : 0;
  if (overflow > 0) for (const item of sorted) item.y = Math.max(top, item.y - overflow);
  return new Map(sorted.map((item) => [item.key, item.y]));
}

export function WaveformViewer({ processed }: { processed: ProcessedResult }) {
  const labelText = useLabel();
  const uiText = useText();
  const container = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(560);
  const [slots, setSlots] = useState<Record<string, number>>({});
  const [hover, setHover] = useState<{ index: number; clientX: number; clientY: number } | null>(null);
  const [showTable, setShowTable] = useState(false);
  const ac = processed.analysis === 'ac';
  const x = processed.x;

  // Keep slots for traces that still exist (a re-run keeps each trace's
  // colour); start from a default pick when nothing survives.
  useEffect(() => {
    setSlots((old) => {
      const keys = new Set(processed.traces.map((t) => t.key));
      const kept = Object.fromEntries(Object.entries(old).filter(([key]) => keys.has(key)));
      if (Object.keys(kept).length > 0) return kept;
      return Object.fromEntries(defaultSelection(processed).map((key, slot) => [key, slot]));
    });
    setHover(null);
  }, [processed]);

  useLayoutEffect(() => {
    const element = container.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => setWidth(Math.max(320, Math.floor(entry.contentRect.width))));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const toggle = (key: string) => setSlots((old) => {
    if (key in old) {
      const next = { ...old };
      delete next[key];
      return next;
    }
    const used = new Set(Object.values(old));
    const free = Array.from({ length: SERIES_SLOTS }, (_, i) => i).find((i) => !used.has(i));
    return free === undefined ? old : { ...old, [key]: free };
  });

  const selected = processed.traces.filter((t) => t.key in slots);
  const groups = useMemo(() => {
    const byId = new Map<string, { group: Group; traces: Trace[] }>();
    for (const trace of selected) {
      const group = groupOf(trace, ac, labelText);
      const entry = byId.get(group.id) ?? { group, traces: [] };
      entry.traces.push(trace);
      byId.set(group.id, entry);
    }
    return [...byId.values()];
  }, [selected, ac, labelText]);

  if (!x || x.values.length === 0) return <p className="sim-empty">{labelText('noWaveformsToDisplay')}</p>;

  const xs = x.values;
  const plotWidth = width - MARGIN.left - MARGIN.right;
  const xMin = xs[0];
  const xMax = xs[xs.length - 1];
  const toX = x.log
    ? (v: number) => MARGIN.left + ((Math.log10(v) - Math.log10(xMin)) / (Math.log10(xMax) - Math.log10(xMin) || 1)) * plotWidth
    : (v: number) => MARGIN.left + ((v - xMin) / (xMax - xMin || 1)) * plotWidth;
  const fromX = (px: number) => {
    const t = (px - MARGIN.left) / plotWidth;
    return x.log ? 10 ** (Math.log10(xMin) + t * (Math.log10(xMax) - Math.log10(xMin))) : xMin + t * (xMax - xMin);
  };
  const xTicks = x.log ? decadeTicks(xMin, xMax) : niceTicks(xMin, xMax, Math.max(3, Math.floor(plotWidth / 90)));

  const onMove = (event: MouseEvent<SVGRectElement>) => {
    const box = event.currentTarget.ownerSVGElement!.getBoundingClientRect();
    const index = nearestIndex(xs, fromX(event.clientX - box.left));
    setHover({ index, clientX: event.clientX, clientY: event.clientY });
  };

  const hoverX = hover ? toX(xs[hover.index]) : null;

  return (
    <div className="sim-wave" ref={container}>
      <div className="sim-wave-picker" role="group" aria-label={labelText('waveformsToShow')}>
        {processed.traces.map((trace) => {
          const slot = slots[trace.key];
          const full = slot === undefined && Object.keys(slots).length >= SERIES_SLOTS;
          return (
            <button
              key={trace.key}
              type="button"
              className={`sim-trace-chip ${slot !== undefined ? 'sim-trace-chip-on' : ''}`}
              aria-pressed={slot !== undefined}
              disabled={full}
              title={full ? uiText('ui.display_up_to_0_waveforms_at_once', SERIES_SLOTS) : undefined}
              onClick={() => toggle(trace.key)}
            >
              <span className="sim-swatch" data-slot={slot ?? 'none'} />
              {trace.label}
            </button>
          );
        })}
      </div>

      {selected.length >= 2 ? (
        <div className="sim-legend" aria-label={labelText('legend')}>
          {selected.map((trace) => (
            <span key={trace.key} className="sim-legend-item">
              <span className="sim-swatch" data-slot={slots[trace.key]} />
              {trace.label}
            </span>
          ))}
        </div>
      ) : null}

      {groups.length === 0 ? <p className="sim-empty">{labelText('selectAWaveformAbove')}</p> : null}

      {groups.map(({ group, traces }) => {
        const [yMin, yMax] = paddedRange(traces.map((t) => t.values));
        const plotHeight = CHART_HEIGHT - MARGIN.top - MARGIN.bottom;
        const toY = (v: number) => MARGIN.top + (1 - (v - yMin) / (yMax - yMin || 1)) * plotHeight;
        const yTicks = niceTicks(yMin, yMax, 4).filter((v) => v >= yMin && v <= yMax);
        const buckets = Math.max(50, Math.floor(plotWidth));
        const ends = traces.length <= 4
          ? spreadLabels(traces.map((t) => ({ key: t.key, y: toY(t.values[t.values.length - 1]) })), MARGIN.top + 4, CHART_HEIGHT - MARGIN.bottom)
          : null;
        return (
          <figure key={group.id} className="sim-chart">
            <figcaption>{group.title} [{group.unit}]</figcaption>
            <svg width={width} height={CHART_HEIGHT} role="img" aria-label={uiText('ui.0_waveforms', group.title)}>
              {yTicks.map((v) => (
                <g key={`y${v}`}>
                  <line className="sim-grid" x1={MARGIN.left} x2={MARGIN.left + plotWidth} y1={toY(v)} y2={toY(v)} />
                  <text className="sim-tick" x={MARGIN.left - 6} y={toY(v)} textAnchor="end" dominantBaseline="middle">
                    {group.unit === 'dB' || group.unit === '°' ? v : formatSi(v, '', 3)}
                  </text>
                </g>
              ))}
              {xTicks.map((v) => (
                <g key={`x${v}`}>
                  <line className="sim-grid" x1={toX(v)} x2={toX(v)} y1={MARGIN.top} y2={CHART_HEIGHT - MARGIN.bottom} />
                  <text className="sim-tick" x={toX(v)} y={CHART_HEIGHT - MARGIN.bottom + 14} textAnchor="middle">
                    {formatSi(v, x.unit, 3)}
                  </text>
                </g>
              ))}
              <rect className="sim-plot-frame" x={MARGIN.left} y={MARGIN.top} width={plotWidth} height={plotHeight} />
              {traces.map((trace) => {
                const kept = decimate(xs, trace.values, buckets);
                const d = kept
                  .filter((i) => Number.isFinite(trace.values[i]))
                  .map((i, n) => `${n === 0 ? 'M' : 'L'}${toX(xs[i]).toFixed(1)},${toY(trace.values[i]).toFixed(1)}`)
                  .join('');
                return <path key={trace.key} className="sim-line" data-slot={slots[trace.key]} d={d} />;
              })}
              {ends ? traces.map((trace) => (
                <text key={`end-${trace.key}`} className="sim-end-label" x={MARGIN.left + plotWidth + 6} y={ends.get(trace.key)} dominantBaseline="middle">
                  {trace.label}
                </text>
              )) : null}
              {hover && hoverX !== null ? (
                <g className="sim-crosshair">
                  <line x1={hoverX} x2={hoverX} y1={MARGIN.top} y2={CHART_HEIGHT - MARGIN.bottom} />
                  {traces.map((trace) => (
                    <circle key={trace.key} data-slot={slots[trace.key]} cx={hoverX} cy={toY(trace.values[hover.index])} r={4} />
                  ))}
                </g>
              ) : null}
              <rect
                className="sim-hit"
                x={MARGIN.left}
                y={0}
                width={plotWidth}
                height={CHART_HEIGHT}
                onMouseMove={onMove}
                onMouseLeave={() => setHover(null)}
              />
            </svg>
          </figure>
        );
      })}

      {hover && selected.length > 0 ? (
        <div className="sim-tooltip" style={{ left: hover.clientX + 14, top: hover.clientY + 14 }} role="status">
          <div className="sim-tooltip-x">{uiText(x.labelKey, x.source)} {formatSi(xs[hover.index], x.unit, 5)}</div>
          {selected.map((trace) => (
            <div key={trace.key} className="sim-tooltip-row">
              <span className="sim-swatch" data-slot={slots[trace.key]} />
              <span>{trace.label}</span>
              <span className="sim-tooltip-value">{formatValue(trace.values[hover.index], groupOf(trace, ac, labelText).unit)}</span>
            </div>
          ))}
        </div>
      ) : null}

      {selected.length > 0 ? (
        <details className="sim-table" open={showTable} onToggle={(event) => setShowTable(event.currentTarget.open)}>
          <summary>{labelText('dataTable')}</summary>
          {showTable ? <WaveTable processed={processed} traces={selected} ac={ac} /> : null}
        </details>
      ) : null}
    </div>
  );
}

/// The same data as numbers, at most ~200 evenly spaced rows.
function WaveTable({ processed, traces, ac }: { processed: ProcessedResult; traces: Trace[]; ac: boolean }) {
  const labelText = useLabel();
  const uiText = useText();
  const xs = processed.x!.values;
  const stride = Math.max(1, Math.ceil(xs.length / 200));
  const rows = xs.map((_, i) => i).filter((i) => i % stride === 0 || i === xs.length - 1);
  return (
    <div className="sim-table-scroll">
      <table>
        <thead>
          <tr>
            <th>{uiText(processed.x!.labelKey, processed.x!.source)}</th>
            {traces.map((t) => <th key={t.key}>{t.label}</th>)}
          </tr>
        </thead>
        <tbody>
          {rows.map((i) => (
            <tr key={i}>
              <td>{formatSi(xs[i], processed.x!.unit, 5)}</td>
              {traces.map((t) => <td key={t.key}>{formatValue(t.values[i], groupOf(t, ac, labelText).unit)}</td>)}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
