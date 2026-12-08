import { useText } from '../common/language';
import { readEz } from './TwoPortResult';
import { useEffect, useMemo, useState, type RefObject } from 'react';
import { createPortal } from 'react-dom';
import { thermalOverlayData } from './PcbThermalAnalysis';
import { createAnalysisSampler, createFarFieldSampler } from './analysisProbe';
import { radiationSlice, type AnalysisStates, type AnalysisKind } from './PcbAnalysisPanel';

/** Keep pointer updates local: moving the mouse must not rerender the board's
 * thousands of SVG paths. Coordinates follow the actual SVG screen transform. */
export function PcbAnalysisProbe({ kind, dc, thermal, emc, radiationVisible, radius, canvasRef, enabled, viewKey }: AnalysisStates & {
  kind: AnalysisKind; radiationVisible: boolean; radius: number; canvasRef: RefObject<SVGSVGElement>;
  enabled: boolean; viewKey: string;
}) {
  const uiText = useText();
  const data = useMemo(() => {
    if (kind === 'dc') {
      const metrics = { drop_mv: [uiText('電圧降下', 'Voltage drop'), 'mV'], voltage_v: [uiText('電位', 'Potential'), 'V'], current_density_a_mm2: [uiText('面内電流密度', 'In-plane current density'), 'A/mm²'], loss_w: [uiText('局所DC損失', 'Local DC loss'), 'W / cell'] };
      const [label, unit] = metrics[dc.metric];
      const read = createAnalysisSampler(dc.report?.result?.cells.filter(c => dc.report!.layers[c.layer_index] === dc.layer) ?? [], dc.metric);
      return { label, unit, layer: dc.layer, status: dc.report?.status, temperature: false, read: (x: number, y: number) => ({ value: read(x,y), detail: '' }) };
    }
    if (kind === 'radiation') {
      const plane = emc.r?.field_plane, field = emc.sample?.ez_rms_v_m;
      if (plane && field) return { label: uiText(`垂直電界 |Ez| · ${emc.sample?.frequency_mhz} MHz`, `Vertical field |Ez| · ${emc.sample?.frequency_mhz} MHz`), unit: 'V/m RMS', layer: '', status: emc.r?.status, temperature: false,
        read: (x: number,y: number) => ({ value: readEz(plane,field,x/10,y/10), detail: `X ${(x/10).toFixed(2)} / Y ${(y/10).toFixed(2)} mm` }) };
      const slice = radiationSlice(emc), port = emc.job?.parameters?.port;
      const read = emc.r && emc.sample && port ? createFarFieldSampler(emc.r.phi_deg, emc.sample.e_rms_v_m[slice] ?? [], port, radius, uiText) : () => ({ value: null, detail: '' });
      return { label: uiText(`遠方界 · ${emc.sample?.frequency_mhz ?? '—'} MHz / ${emc.r?.distance_m ?? '—'} m`, `Far field · ${emc.sample?.frequency_mhz ?? '—'} MHz / ${emc.r?.distance_m ?? '—'} m`), unit: 'V/m RMS', layer: '', status: emc.r?.status, temperature: false,
        read: (x: number, y: number) => { const point = read(x,y); return { ...point, detail: `θ ${emc.r?.theta_deg[slice] ?? '—'}° / ${point.detail}` }; } };
    }
    const temperature = thermal.job?.extension === 'thermal-steady-2d5';
    const read = createAnalysisSampler(thermalOverlayData(thermal).cells, temperature ? 'temperature_c' : 'loss_w');
    return { label: temperature ? uiText('基板温度', 'Board temperature') : uiText('局所DC損失', 'Local DC loss'), unit: temperature ? '°C' : 'W / cell', layer: thermal.layer, status: thermal.job?.result?.status, temperature, read: (x: number, y: number) => ({ value: read(x,y), detail: '' }) };
  }, [uiText, kind, dc.report, dc.metric, dc.layer, thermal.job?.result, thermal.job?.extension, thermal.layer, emc.r, emc.sample, emc.job?.parameters, radius]);
  const visible = enabled && (kind === 'dc' ? dc.visible && !!dc.report?.result : kind === 'thermal' ? thermal.current && thermal.visible && !!thermal.job?.result : emc.valid && emc.job?.status === 'succeeded' && radiationVisible && !!emc.sample);
  const [probe, setProbe] = useState<{ left: number; top: number; x: number; y: number; value: number | null; detail: string } | null>(null);
  useEffect(() => {
    setProbe(null);
    const svg = canvasRef.current;
    if (!visible || !svg) return;
    let frame = 0;
    const clear = () => { cancelAnimationFrame(frame); frame = 0; setProbe(null); };
    const move = (event: globalThis.MouseEvent) => {
      if (event.buttons) { clear(); return; }
      cancelAnimationFrame(frame);
      const { clientX, clientY } = event;
      frame = requestAnimationFrame(() => {
        frame = 0;
        const matrix = svg.getScreenCTM();
        if (!matrix) { setProbe(null); return; }
        const point = new DOMPoint(clientX, clientY).matrixTransform(matrix.inverse());
        setProbe({ x: point.x / 10, y: point.y / 10, ...data.read(point.x, point.y),
          left: Math.max(8, clientX + 240 > window.innerWidth ? clientX - 236 : clientX + 16),
          top: Math.max(8, clientY + 140 > window.innerHeight ? clientY - 136 : clientY + 16) });
      });
    };
    svg.addEventListener('mousemove', move);
    svg.addEventListener('mouseup', move);
    svg.addEventListener('mouseleave', clear);
    // Analysis intercepts presses in React's root capture phase. Listen above
    // that handler so a press always clears the probe before panning.
    window.addEventListener('mousedown', clear, true);
    svg.addEventListener('wheel', clear, { passive: true });
    window.addEventListener('blur', clear);
    return () => {
      cancelAnimationFrame(frame);
      svg.removeEventListener('mousemove', move); svg.removeEventListener('mouseleave', clear);
      svg.removeEventListener('mouseup', move);
      window.removeEventListener('mousedown', clear, true); svg.removeEventListener('wheel', clear);
      window.removeEventListener('blur', clear);
    };
  }, [visible, data, viewKey, canvasRef]);
  if (!visible || !probe) return null;
  return createPortal(<div className="pcb-analysis-probe project-light" role="tooltip" aria-label={uiText('マウス位置の解析値', 'Analysis value at pointer')} style={{ left: probe.left, top: probe.top }}>
    <span>{data.label}{data.layer && <> · {data.layer === 'front_copper' ? 'F.Cu' : data.layer === 'back_copper' ? 'B.Cu' : data.layer}</>}</span>
    <strong>{probe.value === null ? uiText('解析値なし', 'No analysis value') : `${data.temperature ? probe.value.toFixed(1) : Number(probe.value.toPrecision(4))} ${data.unit}`}{probe.value !== null && <small>{data.status === 'estimated' ? uiText('推定', 'Estimated') : uiText('未検証', 'Unverified')}</small>}</strong>
    <span>{kind === 'radiation' ? probe.detail : `X ${probe.x.toFixed(2)} / Y ${probe.y.toFixed(2)} mm`}</span>
  </div>, document.body);
}
