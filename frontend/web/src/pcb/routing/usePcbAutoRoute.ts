import { describeFailure } from '../../common/messages';
import { useEffect, useRef, useState } from 'react';
import { useText } from '../../common/language';
import { LocalBoardCompute } from '../compute/localBoardCompute';
import type { BoardDto } from '../boardSync';
import { isCopperLayer } from '../types';
import type { AutoRouteProgress, PcbLayerId, PcbProjectInput, PcbSegment } from '../types';

type AutoRoutePartial = {
  traces: Array<{ x1: number; y1: number; x2: number; y2: number; layer: string; width: number }>;
  vias: Array<{ x: number; y: number; diameter: number; drill: number }>;
};

function isLocalRuntime(): boolean {
  const hasDesktopBridge = typeof window !== 'undefined'
    && Boolean((window as Window & { airDesktop?: unknown }).airDesktop);
  return hasDesktopBridge || import.meta.env.MODE === 'oss';
}

function netNames(project: PcbProjectInput, traces: readonly PcbSegment[]): string[] {
  return Array.from(new Set([
    ...(project?.schematic?.nets ?? []).map((net) => net.name),
    ...traces.map((trace) => trace.netName ?? '').filter(Boolean),
  ]));
}

async function readErrorMessage(response: Response): Promise<string> {
  const text = await response.text().catch(() => '');
  if (text) {
    try {
      const parsed = JSON.parse(text) as { error?: string };
      if (parsed.error) return parsed.error;
    } catch {
      return text;
    }
  }
  return `HTTP ${response.status}`;
}

/** Auto-placement and A* auto-routing: native Rayon in local runtime, WASM worker in cloud. */
export function usePcbAutoRoute({
  projectId,
  project,
  traces,
  unroutedNets,
  activeLayer,
  persistCurrentBoard,
  applyServerBoard,
  setStatus,
}: {
  projectId: string;
  project: PcbProjectInput;
  traces: readonly PcbSegment[];
  unroutedNets: readonly string[];
  activeLayer: PcbLayerId;
  persistCurrentBoard: () => Promise<BoardDto>;
  applyServerBoard: (board: BoardDto, status: string, recordHistory?: boolean) => void;
  setStatus: (status: string) => void;
}) {
  const uiText = useText();
  const [autoRouteMode, setAutoRouteMode] = useState<'astar'>('astar');
  const [autoRouteMultiLayer, setAutoRouteMultiLayer] = useState(true);
  const [autoRouteOptimize, setAutoRouteOptimize] = useState(true);
  const [autoRouteUnroutedOnly, setAutoRouteUnroutedOnly] = useState(true);
  const [autoRouteTrials, setAutoRouteTrials] = useState(4);
  const [autoRouteRunning, setAutoRouteRunning] = useState(false);
  const [autoRouteProgress, setAutoRouteProgress] = useState<AutoRouteProgress | null>(null);
  const [autoRoutePartial, setAutoRoutePartial] = useState<AutoRoutePartial | null>(null);
  const [autoRouteActiveNets, setAutoRouteActiveNets] = useState<ReadonlySet<string> | null>(null);
  const [lengthTarget, setLengthTarget] = useState('');
  const [lengthTargetNets, setLengthTargetNets] = useState('SD_');
  const compute = useRef(new LocalBoardCompute());
  const generation = useRef(0);
  const nativeRunning = useRef(false);

  const cancelAutoRoute = () => {
    generation.current++;
    if (nativeRunning.current) {
      nativeRunning.current = false;
      void fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/autoroute/cancel`, { method: 'POST' }).catch(() => {});
    }
    compute.current.cancel();
    setAutoRouteRunning(false);
    setAutoRoutePartial(null);
    setAutoRouteActiveNets(null);
    setAutoRouteProgress(null);
    setStatus(uiText('計算を中止しました', 'Cancelled calculation'));
  };

  useEffect(() => {
    setAutoRouteRunning(false);
    setAutoRouteProgress(null);
    setAutoRoutePartial(null);
    setAutoRouteActiveNets(null);
    return () => {
      generation.current++;
      nativeRunning.current = false;
      compute.current.dispose();
    };
  }, [projectId]);

  const autoPlace = async () => {
    if (autoRouteRunning) return;
    const run = ++generation.current;
    setAutoRouteRunning(true);
    setStatus(uiText('自動配置を計算中…', 'Running auto-placement…'));
    try {
      await persistCurrentBoard();
      if (run !== generation.current) return;
      const { result, board } = await compute.current.commit<{ placed: number; skipped_unresolved: string[] }>(projectId, { kind: 'auto_place', options: { replace: true } });
      if (run !== generation.current) return;
      applyServerBoard(board, uiText(`自動配置完了: ${result.placed} 部品`, `Auto-placement finished: ${result.placed} parts`));
    } catch (error) { if (run === generation.current) setStatus(uiText(`自動配置に失敗: ${describeFailure('ja', error)}`, `Auto-placement failed: ${describeFailure('en', error)}`)); }
    finally { if (run === generation.current) setAutoRouteRunning(false); }
  };

  const autoRoute = async () => {
    if (autoRouteRunning) return;
    const run = ++generation.current;
    const layer = isCopperLayer(activeLayer) ? activeLayer : 'front_copper';
    const targetNets = autoRouteUnroutedOnly && unroutedNets.length > 0
      ? Array.from(new Set(unroutedNets))
      : undefined;
    const initialProgress: AutoRouteProgress = {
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
      message: uiText('自動配線を開始中…', 'Starting auto-route…'),
      partial_traces: [],
      partial_vias: [],
    };
    let lastProgress: AutoRouteProgress = initialProgress;
    setAutoRouteRunning(true);
    setAutoRouteProgress(initialProgress);
    setAutoRoutePartial(null);
    setAutoRouteActiveNets(targetNets ? new Set(targetNets) : null);
    setStatus(uiText('自動配線を開始…', 'Starting auto-route…'));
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

      const options = {
        nets: targetNets,
        layer,
        mode: autoRouteMode,
        multi_layer: autoRouteMultiLayer,
        optimize: autoRouteOptimize,
        max_iterations: autoRouteTrials,
        length_targets: lengthTargets,
      };

      if (isLocalRuntime()) {
        nativeRunning.current = true;
        const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;
        const startResponse = await fetch(`${base}/autoroute`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ ...options, run_async: true }),
        });
        if (!startResponse.ok) throw new Error(await readErrorMessage(startResponse));
        if (run !== generation.current) return;

        let finalProgress: AutoRouteProgress | null = null;
        let idlePolls = 0;
        while (run === generation.current) {
          await new Promise((resolve) => setTimeout(resolve, 180));
          if (run !== generation.current) return;
          const progressResponse = await fetch(`${base}/autoroute/progress`, { cache: 'no-store' });
          if (!progressResponse.ok) throw new Error(await readErrorMessage(progressResponse));
          const progress = (await progressResponse.json()) as AutoRouteProgress;
          if (run !== generation.current) return;

          if (progress.status === 'idle' && !progress.running) {
            idlePolls += 1;
            if (idlePolls >= 5) {
              finalProgress = progress;
              break;
            }
            continue;
          }
          idlePolls = 0;
          lastProgress = progress;
          setAutoRouteProgress(progress);
          setAutoRoutePartial({ traces: progress.partial_traces ?? [], vias: progress.partial_vias ?? [] });
          if (progress.running) {
            setStatus(uiText(
              `自動配線中… ${progress.current_net || ''} (${progress.routed}/${progress.total_conns})`,
              `Auto-routing… ${progress.current_net || ''} (${progress.routed}/${progress.total_conns})`,
            ));
          } else if (progress.status !== 'starting') {
            finalProgress = progress;
            break;
          }
        }
        nativeRunning.current = false;
        if (run !== generation.current || !finalProgress) return;
        if (finalProgress.status === 'cancelled') {
          setAutoRouteProgress(null);
          setStatus(uiText('計算を中止しました', 'Cancelled calculation'));
          return;
        }
        if (finalProgress.status === 'error') {
          throw new Error(finalProgress.message || 'Auto-route failed');
        }

        const boardResponse = await fetch(base, { cache: 'no-store' });
        if (!boardResponse.ok) throw new Error(await readErrorMessage(boardResponse));
        const nextProject = (await boardResponse.json()) as { board?: BoardDto };
        if (run !== generation.current) return;
        if (!nextProject.board) throw new Error('Routed board payload was empty');
        const summary = finalProgress.message || uiText('自動配線完了', 'Auto-route finished');
        applyServerBoard(nextProject.board, summary);
        setAutoRouteProgress({
          ...finalProgress,
          running: false,
          status: 'done',
          message: summary,
          partial_traces: [],
          partial_vias: [],
        });
      } else {
        const { result, board } = await compute.current.commit<{
          nets_routed: number;
          remaining_shorts: number;
          unrouted_connections?: unknown[];
        }>(projectId, { kind: 'autoroute', options }, progress => {
          if (run !== generation.current) return;
          lastProgress = progress;
          setAutoRouteProgress(progress);
          setAutoRoutePartial({ traces: progress.partial_traces ?? [], vias: progress.partial_vias ?? [] });
          setStatus(uiText(
            `自動配線中… ${progress.current_net || ''} (${progress.routed}/${progress.total_conns})`,
            `Auto-routing… ${progress.current_net || ''} (${progress.routed}/${progress.total_conns})`,
          ));
        });
        if (run !== generation.current) return;
        const unroutedCount = result.unrouted_connections?.length ?? 0;
        const summary = unroutedCount > 0
          ? uiText(
            `自動配線完了: ${result.nets_routed} ネット接続 (未配線 ${unroutedCount} 件)`,
            `Auto-route finished: ${result.nets_routed} net(s) routed (${unroutedCount} unrouted)`,
          )
          : uiText(`自動配線完了: ${result.nets_routed} ネットを接続`, `Auto-route finished: ${result.nets_routed} net(s) routed`);
        applyServerBoard(board, summary);
        setAutoRouteProgress({
          ...lastProgress,
          running: false,
          status: 'done',
          message: summary,
          partial_traces: [],
          partial_vias: [],
        });
      }
    } catch (error) {
      nativeRunning.current = false;
      if (run === generation.current) {
        const errorMessage = uiText(`自動配線に失敗: ${describeFailure('ja', error)}`, `Auto-route failed: ${describeFailure('en', error)}`);
        if ((error as Error).name === 'AbortError') {
          setAutoRouteProgress(null);
        } else {
          setAutoRouteProgress({
            ...lastProgress,
            running: false,
            status: 'error',
            message: errorMessage,
            partial_traces: [],
            partial_vias: [],
          });
        }
        setStatus(errorMessage);
      }
    } finally {
      if (run === generation.current) {
        nativeRunning.current = false;
        setAutoRouteRunning(false);
        setAutoRoutePartial(null);
        setAutoRouteActiveNets(null);
      }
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
    autoRouteUnroutedOnly,
    setAutoRouteUnroutedOnly,
    autoRouteTrials,
    setAutoRouteTrials,
    autoRouteRunning,
    autoRouteProgress,
    autoRoutePartial,
    autoRouteActiveNets,
    lengthTarget,
    setLengthTarget,
    lengthTargetNets,
    setLengthTargetNets,
  };
}
