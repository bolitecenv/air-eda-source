import { LocalBoardCompute } from '../compute/localBoardCompute';
import { previewFromDto, type LengthTuneDto } from '../../common/lengthTuning';
import { useEffect, useRef, useState } from 'react';
import { useText } from '../../common/language';
import type { BoardDto } from '../boardSync';
import type { PcbSegment } from '../types';
import {
  commitLengthTune,
  type LengthTuneRequest,
  type SerpentineGeometry,
  type TuneHud,
  type TuneRun,
} from '../../common/lengthTuning';

/** Interactive KiCad-style meander tuning of one stored copper or silkscreen line. */
export function usePcbLengthTuning({
  projectId,
  routingRevision,
  flushPendingWrite,
  applyServerBoard,
  clearSelection,
  setStatus,
}: {
  projectId: string;
  routingRevision: object | string | number;
  flushPendingWrite: () => Promise<void>;
  applyServerBoard: (board: BoardDto, status: string) => void;
  clearSelection: () => void;
  setStatus: (status: string) => void;
}) {
  const uiText = useText();
  const explain = (error: unknown) => {
    const message = (error as Error).message;
    const reasons: Record<string, string> = {
      'Curve too tight for this meander': '曲がりが急です。振幅を小さくするか、区間を変えてください。',
      'Target length already reached': 'すでに目標長に達しています。',
      'Cannot move an interior pad or via': 'パッドやビアをまたがない区間を選んでください。',
      'Cannot move a branch': '分岐をまたがない区間を選んでください。',
      'Meander violates copper or board-edge clearance': '他の銅箔や基板端との間隔が不足しています。',
      'Meander would touch another segment': '別の配線区間に接触します。',
      'Bend radius too small': '折り返し半径が小さすぎます。',
      'Meander folds too close. Increase spacing or reduce amplitude': '折り返しが近すぎます。間隔を広げるか振幅を小さくしてください。',
    };
    return uiText(reasons[message] ?? message, message);
  };
  const compute = useRef(new LocalBoardCompute());
  useEffect(() => {
    compute.current.cancel();
    previewBusy.current = false;
    requestSequenceRef.current++;
    setTunePreview(null);
    setTuneHud(null);
  }, [projectId, routingRevision]);
  useEffect(() => () => compute.current.dispose(), []);
  const preview = async (id: string, request: LengthTuneRequest) => {
    const local = await compute.current.preview<LengthTuneDto>(id, { x: request.x, y: request.y, target: request.target, tolerance: request.tolerance, trace_id: request.traceId, meander: request.meander, visible_layers: request.visibleLayers });
    return previewFromDto(local);
  };
  const [meander, setMeander] = useState({
    min_amplitude_mm: '0.1', max_amplitude_mm: '1', spacing_mm: '0.6', radius_percent: '100',
  });
  const [lengthTuneTarget, setLengthTuneTarget] = useState('');
  const [lengthTuneTolerance, setLengthTuneTolerance] = useState('0.5');
  const [tuneRun, setTuneRun] = useState<TuneRun | null>(null);
  const [tunePreview, setTunePreview] = useState<SerpentineGeometry | null>(null);
  const [tuneHud, setTuneHud] = useState<TuneHud | null>(null);
  const dragStart = useRef<[number, number]>([0, 0]);
  const tunePointerRef = useRef<{ x: number; y: number } | null>(null);
  const requestSequenceRef = useRef(0);
  const previewBusy = useRef(false);
  const ready = useRef<Promise<void>>(Promise.resolve());

  const targetAndTolerance = () => {
    const targetMm = Number(lengthTuneTarget);
    if (lengthTuneTarget.trim() && (!Number.isFinite(targetMm) || targetMm <= 0)) {
      setStatus(uiText('等長配線: 目標長を正の数または空欄にしてください', 'Length tuning: enter a positive length or leave blank'));
      return null;
    }
    const toleranceMm = parseFloat(lengthTuneTolerance);
    const settings = {
      min_amplitude_mm: Number(meander.min_amplitude_mm),
      max_amplitude_mm: Number(meander.max_amplitude_mm),
      spacing_mm: Number(meander.spacing_mm),
      radius_percent: Number(meander.radius_percent),
    };
    if (Object.values(settings).some(v => !Number.isFinite(v) || v <= 0)
        || settings.radius_percent > 100 || settings.min_amplitude_mm > settings.max_amplitude_mm
        || settings.max_amplitude_mm + 1e-9 < settings.spacing_mm * settings.radius_percent / 100) {
      setStatus(uiText('振幅・間隔・半径を確認してください。最大振幅は直径以上が必要です。', 'Check the dimensions. Maximum amplitude must cover the bend diameter.'));
      return null;
    }
    return { meander: { ...settings, start: dragStart.current }, target: targetMm * 10, tolerance: (Number.isNaN(toleranceMm) ? 0.5 : Math.max(0, toleranceMm)) * 10 };
  };

  const adoptPreview = (run: TuneRun, geometry: SerpentineGeometry, target: number) => {
    setTuneRun(run);
    setTunePreview(geometry);
    // Suppress signed zero at the HUD's 0.1 mm precision.
    const delta = Math.abs(geometry.delta) < 0.5 ? 0 : geometry.delta / 10;
    setTuneHud({ current: geometry.netLen / 10, target: target / 10, delta });
  };

  const beginLengthTune = (line: PcbSegment, x: number, y: number) => {
    dragStart.current = [x, y];
    if (!targetAndTolerance()) return;
    clearLengthTune();
    clearSelection();
    // Capture synchronously so quick drags also work while the worker starts.
    setTuneRun({ id: line.id, netName: line.netName ?? '', layer: line.layer, width: line.width,
      x0: line.x1, y0: line.y1, x1: line.x2, y1: line.y2,
      horizontal: Math.abs(line.x2-line.x1) > Math.abs(line.y2-line.y1) });
    ready.current = flushPendingWrite();
    const save = ready.current;
    void save.catch((error: Error) => {
      if (ready.current !== save) return;
      clearLengthTune();
      setStatus(error.message);
    });
    setStatus(uiText('配線に沿って範囲を選び、横に離して振幅を調整。マウスを離して確定、Escで中止', 'Drag along the route to select the span, across to set amplitude. Release to commit or Esc to cancel.'));
  };

  const previewAfterSave = async (sequence: number, request: LengthTuneRequest) => {
    await ready.current;
    if (sequence !== requestSequenceRef.current) throw new DOMException('Cancelled', 'AbortError');
    return preview(projectId, request);
  };

  const updateLengthTune = (x: number, y: number) => {
    const run = tuneRun;
    const intent = targetAndTolerance();
    if (!run || !intent) return;
    tunePointerRef.current = { x, y };
    // Coalesce moves while WASM loads and always render the last pointer.
    if (previewBusy.current) return;
    previewBusy.current = true;
    const sequence = ++requestSequenceRef.current;
    void (async () => {
      try {
        while (tunePointerRef.current && sequence === requestSequenceRef.current) {
          const pointer = tunePointerRef.current;
          const result = await previewAfterSave(sequence, { ...pointer, ...intent, traceId: run.id });
          if (sequence !== requestSequenceRef.current) return;
          adoptPreview(result.run, result.geometry, intent.target);
          if (pointer === tunePointerRef.current) return;
        }
      } catch (error) {
        if (sequence === requestSequenceRef.current) {
          setTunePreview(null);
          setTuneHud(null);
          setStatus(uiText(`等長配線: ${explain(error)}`, `Length tuning: ${explain(error)}`));
        }
      } finally {
        if (sequence === requestSequenceRef.current) previewBusy.current = false;
      }
    })();
  };

  const clearLengthTune = () => {
    previewBusy.current = false;
    compute.current.cancel();
    requestSequenceRef.current += 1;
    setTuneRun(null);
    setTunePreview(null);
    setTuneHud(null);
    tunePointerRef.current = null;
  };

  const finishLengthTune = () => {
    const run = tuneRun;
    const pointer = tunePointerRef.current;
    const intent = targetAndTolerance();
    if (!run || !pointer || !intent) return clearLengthTune();
    const requestSequence = ++requestSequenceRef.current;
    setTuneRun(null);
    void previewAfterSave(requestSequence, { traceId: run.id, ...pointer, ...intent })
      .then(({ geometry }) => {
        if (!geometry.teeth) throw new Error(uiText('配線に沿って選択区間を広げるか、間隔・目標長を調整してください', 'Select a longer span or adjust spacing or target length'));
        if (requestSequence !== requestSequenceRef.current) {
          throw new DOMException(uiText('計算を中止しました', 'Cancelled calculation'), 'AbortError');
        }
        return commitLengthTune(projectId, { traceId: run.id, ...pointer, ...intent });
      })
      .then(({ board, run: committedRun, geometry }) => {
        if (requestSequence !== requestSequenceRef.current) return;
        applyServerBoard(board as BoardDto, 'Length tune saved to project');
        if (!intent.target) {
          const length = (geometry.netLen / 10).toFixed(2);
          setStatus(uiText(`ミアンダを確定しました（${geometry.teeth}回、${length} mm）`, `Meander saved (${geometry.teeth} turns, ${length} mm)`));
          clearLengthTune();
          return;
        }
        const matched = Math.abs(geometry.delta) <= intent.tolerance + 1e-7;
        const delta = Math.abs(geometry.delta) < 0.5 ? '0.0' : (geometry.delta / 10).toFixed(1);
        setStatus(uiText(
          `${matched ? "等長配線完了" : "部分調整・目標未達"}: ${committedRun.netName} → ${(geometry.netLen / 10).toFixed(1)}mm / 目標 ${(intent.target / 10).toFixed(1)}mm（Δ ${delta}mm）`,
          `${matched ? "Length tuning complete" : "Partial tune, target missed"}: ${committedRun.netName} → ${(geometry.netLen / 10).toFixed(1)}mm / target ${(intent.target / 10).toFixed(1)}mm (Δ ${delta}mm)`,
        ));
        clearLengthTune();
      })
      .catch((error: unknown) => {
        if (requestSequence === requestSequenceRef.current) {
          setStatus(uiText(`等長配線の保存に失敗: ${explain(error)}`, `Failed to save length tuning: ${explain(error)}`));
          clearLengthTune();
        }
      });
  };

  return {
    beginLengthTune,
    updateLengthTune,
    finishLengthTune,
    clearLengthTune,
    meander, setMeander,
    lengthTuneTarget,
    setLengthTuneTarget,
    lengthTuneTolerance,
    setLengthTuneTolerance,
    tuneRun,
    tunePreview,
    tuneHud,
  };
}
