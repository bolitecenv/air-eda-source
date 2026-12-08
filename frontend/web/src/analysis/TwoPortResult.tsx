import { useText } from '../common/language';
import { memo } from 'react';

export type FieldPlane = { x_mm: number[]; y_mm: number[]; depth_mm: number };
export type PortSample = { frequency_mhz: number; s11_db: number; s21_db?: number; ez_rms_v_m?: number[] };

export function Spectrum({ samples, selected, select }: { samples: PortSample[]; selected: number; select: (index: number) => void }) {
  const uiText = useText();
  const left = 34, right = 244, top = 12, bottom = 91;
  const first = samples[0].frequency_mhz, last = samples[samples.length - 1].frequency_mhz;
  const x = (i: number) => last === first ? (left + right) / 2 : left + (right-left)*(samples[i].frequency_mhz-first)/(last-first);
  const floor = Math.min(-10, 10*Math.floor(Math.min(...samples.flatMap(s => [s.s11_db, s.s21_db ?? 0]))/10));
  const ceil = Math.max(0, 10*Math.ceil(Math.max(...samples.flatMap(s => [s.s11_db, s.s21_db ?? 0]))/10));
  const index = samples[selected] ? selected : 0;
  const y = (v: number) => bottom - (bottom-top)*(v-floor)/(ceil-floor);
  const colors = { s21_db: '#a54a0b', s11_db: '#24649a' };
  const sample = samples[selected] ?? samples[0];
  return <div className="pcb-two-port-spectrum">
    <svg viewBox="0 0 252 111" role="group" aria-label={uiText('透過・反射特性', 'Transmission and reflection')}>
      {[ceil, (ceil+floor)/2, floor].map(db => <g key={db}><path d={`M${left},${y(db)}H${right}`} stroke="#bac3c8" /><text x={left-3} y={y(db)+3} textAnchor="end">{db}</text></g>)}
      <path d={`M${x(index)},${top}V${bottom}`} stroke="#656e74" strokeDasharray="2 3"/>
      <text x={left} y="106">{first} MHz</text>{first !== last && <text x={right} y="106" textAnchor="end">{last} MHz</text>}
      {(['s11_db','s21_db'] as const).map(key => <polyline key={key} fill="none" stroke={colors[key]} strokeWidth="2" points={samples.map((s,i) => [x(i), y(s[key]!)].join(',')).join(' ')}/>)}
      {samples.map((s,i) => <g key={s.frequency_mhz} role="button" tabIndex={0} aria-label={uiText(`${s.frequency_mhz} MHz を表示`, `Show ${s.frequency_mhz} MHz`)} aria-pressed={i===index}
        onClick={() => select(i)} onKeyDown={e => { if (e.key==='Enter'||e.key===' ') { e.preventDefault(); select(i); } }}>
        <circle cx={x(i)} cy={y(s.s21_db!)} r={i===index?4:2.5} fill={colors.s21_db}/><circle cx={x(i)} cy={y(s.s21_db!)} r="8" fill="transparent"/>
      </g>)}
    </svg>
    <div><span style={{color:colors.s21_db}}>S21 {sample.s21_db?.toFixed(2)} dB</span> · <span style={{color:colors.s11_db}}>S11 {sample.s11_db.toFixed(2)} dB</span></div>
  </div>;
}

export function fieldPeak(samples: PortSample[]) {
  return samples.reduce((max,s) => (s.ez_rms_v_m ?? []).reduce((a,v) => Math.max(a,v), max), 0);
}

// Each value is an Ez-edge sample. Bound its display cell by the midpoints
// between neighbouring samples and keep the outer edge at the last sample.
function boundaries(a: number[]) {
  return [a[0], ...a.slice(1).map((v,i) => (v+a[i])/2), a[a.length-1]];
}

export function readEz(plane: FieldPlane, field: number[], x: number, y: number) {
  const nearest = (a: number[], v: number) => a.reduce((best, p, i) => Math.abs(v-p)<Math.abs(v-a[best]) ? i : best, 0);
  if (x<plane.x_mm[0] || x>plane.x_mm.at(-1)! || y<plane.y_mm[0] || y>plane.y_mm.at(-1)!) return null;
  return field[nearest(plane.y_mm,y)*plane.x_mm.length+nearest(plane.x_mm,x)] ?? null;
}

export const EzOverlay = memo(function EzOverlay({plane, field, peak}: {plane: FieldPlane; field: number[]; peak: number}) {
  const uiText = useText();
  const xx = boundaries(plane.x_mm), yy = boundaries(plane.y_mm);
  return <g aria-label={uiText('基板内の垂直電界分布', 'Vertical electric field inside the board')} pointerEvents="none" shapeRendering="crispEdges">
    {field.map((v,i) => {
      const x=i%plane.x_mm.length, y=Math.floor(i/plane.x_mm.length);
      const level=peak>0 ? Math.round(240*(1-Math.min(v/peak,1))) : 240;
      return <rect key={i} x={10*xx[x]} y={10*yy[y]} width={10*(xx[x+1]-xx[x])} height={10*(yy[y+1]-yy[y])} fill={`hsl(${level} 83% 48%)`}/>;
    })}
  </g>;
});
