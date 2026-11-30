import { useEffect, useRef, useState } from 'react';
import { LocalBoardCompute } from '../compute/localBoardCompute';
import type { BoardDto } from '../boardSync';
import { isCopperLayer } from '../types';
import type { AutoRouteProgress, PcbLayerId, PcbProjectInput, PcbSegment } from '../types';

type AutoRoutePartial = {
  traces: Array<{ x1: number; y1: number; x2: number; y2: number; layer: string; width: number }>;
  vias: Array<{ x: number; y: number; diameter: number; drill: number }>;
};

function netNames(project: PcbProjectInput, traces: readonly PcbSegment[]): string[] {
  return Array.from(new Set([
    ...(project?.schematic?.nets ?? []).map((net) => net.name),
    ...traces.map((trace) => trace.netName ?? '').filter(Boolean),
  ]));
}

/** Worker-based placement and A* routing with server-validated commits. */
export function usePcbAutoRoute({
  projectId,
  project,
  traces,
  activeLayer,
  persistCurrentBoard,
  applyServerBoard,
  setStatus,
}: {
  projectId: string;
  project: PcbProjectInput;
  traces: readonly PcbSegment[];
  activeLayer: PcbLayerId;
  persistCurrentBoard: () => Promise<BoardDto>;
  applyServerBoard: (board: BoardDto, status: string, recordHistory?: boolean) => void;
  setStatus: (status: string) => void;
}) {
  const [autoRouteMode, setAutoRouteMode] = useState<'astar'>('astar');
  const [autoRouteMultiLayer, setAutoRouteMultiLayer] = useState(true);
  const [autoRouteOptimize, setAutoRouteOptimize] = useState(true);
  const [autoRouteTrials, setAutoRouteTrials] = useState(4);
  const [autoRouteRunning, setAutoRouteRunning] = useState(false);
  const [autoRouteProgress, setAutoRouteProgress] = useState<AutoRouteProgress | null>(null);
  const [autoRoutePartial, setAutoRoutePartial] = useState<AutoRoutePartial | null>(null);
  const [lengthTarget, setLengthTarget] = useState('');
  const [lengthTargetNets, setLengthTargetNets] = useState('SD_');
  const compute = useRef(new LocalBoardCompute());
  const generation = useRef(0);
  const cancelAutoRoute = () => {
    generation.current++; compute.current.cancel(); setAutoRouteRunning(false); setAutoRoutePartial(null);
    setAutoRouteProgress(null); setStatus('計算を中止しました');
  };
  useEffect(() => {
    setAutoRouteRunning(false); setAutoRouteProgress(null); setAutoRoutePartial(null);
    return () => { generation.current++; compute.current.dispose(); };
  }, [projectId]);
  const autoPlace = async () => {
    if (autoRouteRunning) return;
    const run = ++generation.current; setAutoRouteRunning(true); setStatus('自動配置を計算中…');
    try {
      await persistCurrentBoard();
      if (run !== generation.current) return;
      const { result, board } = await compute.current.commit<{ placed: number; skipped_unresolved: string[] }>(projectId, { kind: 'auto_place', options: { replace: true } });
      if (run !== generation.current) return;
      applyServerBoard(board, `自動配置完了: ${result.placed} 部品`);
    } catch (error) { if (run === generation.current) setStatus(`自動配置に失敗: ${(error as Error).message}`); }
    finally { if (run === generation.current) setAutoRouteRunning(false); }
  };

  const autoRoute = async () => {
    if (autoRouteRunning) return;
    const run = ++generation.current;
    const layer = isCopperLayer(activeLayer) ? activeLayer : 'front_copper';
    setAutoRouteRunning(true);
    setAutoRouteProgress({
      running: true,
      status: 'starting',
      step: 0,
      total_steps: 0,
      routed: 0,
      total_conns: 0,
      threads: 0,
      elapsed_ms: 0,
      current_net: '',
      trial: 1,
      trials: 1,
      message: '自動配線を開始中…',
      partial_traces: [],
      partial_vias: [],
    });
    setAutoRoutePartial(null);
    setStatus('自動配線を開始…');
    try {
      await persistCurrentBoard();
      let lengthTargets: Record<string, number> | undefined;
      const targetMm = parseFloat(lengthTarget.trim());
      if (lengthTarget.trim() && !Number.isNaN(targetMm) && targetMm > 0) {
        const prefix = lengthTargetNets.trim() || 'SD_';
        const matchedNets = netNames(project, traces).filter((name) => name.startsWith(prefix));
        if (matchedNets.length > 0) {
          lengthTargets = Object.fromEntries(matchedNets.map((name) => [name, targetMm * 10]));
        }
      }
      if (run !== generation.current) return;
      const { result, board } = await compute.current.commit<{ nets_routed: number; remaining_shorts: number }>(projectId, {
        kind: 'autoroute', options: { layer, mode: autoRouteMode, multi_layer: autoRouteMultiLayer, optimize: autoRouteOptimize, max_iterations: autoRouteTrials, length_targets: lengthTargets },
      }, progress => {
        if (run !== generation.current) return;
        setAutoRouteProgress(progress);
        setAutoRoutePartial({ traces: progress.partial_traces ?? [], vias: progress.partial_vias ?? [] });
        setStatus(`自動配線中… ${progress.current_net || ''} (${progress.routed}/${progress.total_conns})`);
      });
      if (run !== generation.current) return;
      applyServerBoard(board, `自動配線完了: ${result.nets_routed} ネットを接続`);
      setAutoRouteProgress(null);
    } catch (error) {
      if (run === generation.current) { setAutoRouteProgress(null); setStatus(`自動配線に失敗: ${(error as Error).message}`); }
    } finally {
      if (run === generation.current) { setAutoRouteRunning(false); setAutoRoutePartial(null); }
    }
  };

  return {
    autoPlace,
    cancelAutoRoute,
    autoRoute,
    autoRouteMode,
    setAutoRouteMode,
    autoRouteMultiLayer,
    setAutoRouteMultiLayer,
    autoRouteOptimize,
    setAutoRouteOptimize,
    autoRouteTrials,
    setAutoRouteTrials,
    autoRouteRunning,
    autoRouteProgress,
    autoRoutePartial,
    lengthTarget,
    setLengthTarget,
    lengthTargetNets,
    setLengthTargetNets,
  };
}
