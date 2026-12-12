import { LocalBoardCompute } from '../compute/localBoardCompute';
import { previewFromDto, type LengthTuneDto } from '../../common/lengthTuning';
import { useEffect, useRef, useState } from 'react';
import { useText } from '../../common/language';
import type { BoardDto } from '../boardSync';
import type { PcbLayerId } from '../types';
import {
  commitLengthTune,
  type LengthTuneRequest,
  type SerpentineGeometry,
  type TuneHud,
  type TuneRun,
} from '../../common/lengthTuning';

/** Interactive KiCad-style meander tuning of one server-resolved copper run. */
export function usePcbLengthTuning({
  projectId,
  routingRevision,
  visibleLayers,
  applyServerBoard,
  clearSelection,
  setStatus,
}: {
  projectId: string;
  routingRevision: object | string | number;
  visibleLayers: ReadonlySet<PcbLayerId>;
  applyServerBoard: (board: BoardDto, status: string) => void;
  clearSelection: () => void;
  setStatus: (status: string) => void;
}) {
  const uiText = useText();
  const compute = useRef(new LocalBoardCompute());
  useEffect(() => { compute.current.cancel(); requestSequenceRef.current++; setTunePreview(null); }, [projectId, routingRevision]);
  useEffect(() => () => compute.current.dispose(), []);
  const preview = async (id: string, request: LengthTuneRequest) => {
    const local = await compute.current.preview<LengthTuneDto>(id, { x: request.x, y: request.y, target: request.target, tolerance: request.tolerance, trace_id: request.traceId, visible_layers: request.visibleLayers });
    return previewFromDto(local);
  };
  const [lengthTuneTarget, setLengthTuneTarget] = useState('');
  const [lengthTuneTolerance, setLengthTuneTolerance] = useState('0.5');
  const [tuneRun, setTuneRun] = useState<TuneRun | null>(null);
  const [tunePreview, setTunePreview] = useState<SerpentineGeometry | null>(null);
  const [tuneHud, setTuneHud] = useState<TuneHud | null>(null);
  const tunePointerRef = useRef<{ x: number; y: number } | null>(null);
  const requestSequenceRef = useRef(0);
  const lastTuneFetchRef = useRef(0);

  const targetAndTolerance = (): { target: number; tolerance: number } | null => {
    const targetMm = parseFloat(lengthTuneTarget);
    if (!lengthTuneTarget.trim() || Number.isNaN(targetMm) || targetMm <= 0) {
      setStatus(uiText('等張配線: 先にターゲット長 (mm) を指定してください', 'Length tuning: set a target length (mm) first'));
      return null;
    }
    const toleranceMm = parseFloat(lengthTuneTolerance);
    return { target: targetMm * 10, tolerance: (Number.isNaN(toleranceMm) ? 0.5 : Math.max(0, toleranceMm)) * 10 };
  };

  const adoptPreview = (run: TuneRun, geometry: SerpentineGeometry, target: number) => {
    setTuneRun(run);
    setTunePreview(geometry);
    setTuneHud({ current: geometry.netLen / 10, target: target / 10, delta: geometry.delta / 10 });
  };

  const beginLengthTune = (x: number, y: number) => {
    const intent = targetAndTolerance();
    if (!intent) return;
    const requestSequence = ++requestSequenceRef.current;
    tunePointerRef.current = { x, y };
    setTunePreview(null);
    setTuneHud(null);
    void preview(projectId, { x, y, target: intent.target, tolerance: intent.tolerance, visibleLayers: [...visibleLayers] })
      .then(({ run, geometry }) => {
        if (requestSequence !== requestSequenceRef.current) return;
        clearSelection();
        adoptPreview(run, geometry, intent.target);
        setStatus(uiText(
          `等張配線: ${run.netName} を選択。ドラッグでメアンダ調整（目標 ${(intent.target / 10).toFixed(1)}mm）`,
          `Length tuning: ${run.netName} selected. Drag to shape meander (target ${(intent.target / 10).toFixed(1)}mm)`,
        ));
      })
      .catch((error: unknown) => {
        if (requestSequence === requestSequenceRef.current) {
          setStatus(uiText(`等張配線: ${(error as Error).message}`, `Length tuning: ${(error as Error).message}`));
        }
      });
  };

  const updateLengthTune = (x: number, y: number) => {
    const run = tuneRun;
    const intent = targetAndTolerance();
    if (!run || !intent) return;
    tunePointerRef.current = { x, y };
    const now = Date.now();
    if (now - lastTuneFetchRef.current < 33) return;
    lastTuneFetchRef.current = now;
    const requestSequence = ++requestSequenceRef.current;
    void preview(projectId, { x, y, target: intent.target, tolerance: intent.tolerance, traceId: run.id })
      .then(({ run: refreshedRun, geometry }) => {
        if (requestSequence === requestSequenceRef.current) adoptPreview(refreshedRun, geometry, intent.target);
      })
      .catch((error: unknown) => {
        if (requestSequence === requestSequenceRef.current) {
          setStatus(uiText(`等張配線: ${(error as Error).message}`, `Length tuning: ${(error as Error).message}`));
        }
      });
  };

  const clearLengthTune = () => {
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
    if (!run || !pointer || !intent) return;
    const requestSequence = ++requestSequenceRef.current;
    void preview(projectId, { traceId: run.id, ...pointer, ...intent })
      .then(() => {
        if (requestSequence !== requestSequenceRef.current) {
          throw new DOMException(uiText('計算を中止しました', 'Cancelled calculation'), 'AbortError');
        }
        return commitLengthTune(projectId, { traceId: run.id, ...pointer, ...intent });
      })
      .then(({ board, run: committedRun, geometry }) => {
        if (requestSequence !== requestSequenceRef.current) return;
        applyServerBoard(board as BoardDto, 'Length tune saved to project');
        setStatus(uiText(
          `等張配線完了: ${committedRun.netName} → ${(geometry.netLen / 10).toFixed(1)}mm / 目標 ${(intent.target / 10).toFixed(1)}mm（Δ ${(geometry.delta / 10).toFixed(1)}mm）`,
          `Length tuning complete: ${committedRun.netName} → ${(geometry.netLen / 10).toFixed(1)}mm / target ${(intent.target / 10).toFixed(1)}mm (Δ ${(geometry.delta / 10).toFixed(1)}mm)`,
        ));
        clearLengthTune();
      })
      .catch((error: unknown) => {
        if (requestSequence === requestSequenceRef.current) {
          setStatus(uiText(`等張配線の保存に失敗: ${(error as Error).message}`, `Failed to save length tuning: ${(error as Error).message}`));
          clearLengthTune();
        }
      });
  };

  return {
    beginLengthTune,
    updateLengthTune,
    finishLengthTune,
    clearLengthTune,
    lengthTuneTarget,
    setLengthTuneTarget,
    lengthTuneTolerance,
    setLengthTuneTolerance,
    tuneRun,
    tunePreview,
    tuneHud,
  };
}
