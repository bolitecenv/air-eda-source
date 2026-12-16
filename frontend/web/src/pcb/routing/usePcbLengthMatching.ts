import { describeFailure } from '../../common/messages';
import { LocalBoardCompute } from '../compute/localBoardCompute';
import { useEffect, useRef, useState } from 'react';
import { useText } from '../../common/language';
import type { BoardDto } from '../boardSync';
import type { DiffPair, DiffPairMatchResult } from '../types';

type MatchLengthsResult = {
  target: number;
  tolerance: number;
  nets_matched: number;
  traces_added: number;
  results: Array<{ net: string; before: number; after: number; traces_added: number; target: number }>;
};

type RoutingSummary = {
  nets: string[];
  lengths: Record<string, number>;
  diff_pairs: Array<{ base: string; plus: string; minus: string; len_plus: number; len_minus: number }>;
};

/** Local length matching with authoritative server validation. */
export function usePcbLengthMatching({
  projectId,
  routingRevision,
  persistCurrentBoard,
  applyServerBoard,
  setStatus,
}: {
  projectId: string;
  /** Changes when the server-owned board/schematic mirror changes. */
  routingRevision: unknown;
  persistCurrentBoard(): Promise<BoardDto>;
  applyServerBoard: (board: BoardDto, status: string, recordHistory?: boolean) => void;
  setStatus: (status: string) => void;
}) {
  const uiText = useText();
  const compute = useRef(new LocalBoardCompute());
  const generation = useRef(0);
  useEffect(() => {
    setLengthMatchBusy(false); setDiffPairBusy(false); setLengthMatchResult(null); setDiffPairResult(null); setDiffPairs([]);
    return () => { generation.current++; compute.current.dispose(); };
  }, [projectId]);
  const [lengthMatchBusy, setLengthMatchBusy] = useState(false);
  const [lengthMatchNets, setLengthMatchNets] = useState('SD_');
  const [lengthMatchTarget, setLengthMatchTarget] = useState('');
  const [lengthMatchTolerance, setLengthMatchTolerance] = useState('1.0');
  const [lengthMatchResult, setLengthMatchResult] = useState<MatchLengthsResult | null>(null);
  const [diffPairs, setDiffPairs] = useState<DiffPair[]>([]);
  const [diffPairManual, setDiffPairManual] = useState('');
  const [diffPairOffset, setDiffPairOffset] = useState('0');
  const [diffPairTolerance, setDiffPairTolerance] = useState('0.5');
  const [diffPairBusy, setDiffPairBusy] = useState(false);
  const [diffPairResult, setDiffPairResult] = useState<DiffPairMatchResult[] | null>(null);
  const [routingSummary, setRoutingSummary] = useState<RoutingSummary>({ nets: [], lengths: {}, diff_pairs: [] });

  useEffect(() => {
    let cancelled = false;
    void fetch(`/api/v1/projects/${projectId}/board/routing-summary`)
      .then((response) => response.ok ? response.json() : Promise.reject(new Error(`${response.status}`)))
      .then((summary: RoutingSummary) => { if (!cancelled) setRoutingSummary(summary); })
      .catch(() => { if (!cancelled) setRoutingSummary({ nets: [], lengths: {}, diff_pairs: [] }); });
    return () => { cancelled = true; };
  }, [projectId, routingRevision]);
  const availableNets = routingSummary.nets;

  const cancelLengthMatching = () => {
    generation.current++; compute.current.cancel(); setLengthMatchBusy(false); setDiffPairBusy(false);
    setStatus(uiText('計算を中止しました', 'Cancelled calculation'));
  };

  const matchLengths = async (mode: boolean | "bezier" = false, groupFile?: File) => {
    if (lengthMatchBusy || diffPairBusy) return;
    const reconstructOnly = Boolean(mode);
    const raw = lengthMatchNets.trim();
    let nets: string[] | undefined;
    if (raw && !groupFile) {
      nets = raw.includes(',')
        ? raw.split(',').map((name) => name.trim()).filter(Boolean)
        : availableNets.filter((name) => name.startsWith(raw));
      if (nets.length === 0) {
        setStatus(uiText(`等長配線: ネットが見つかりません (${raw})`, `Length matching: no nets found (${raw})`));
        return;
      }
    }
    if (reconstructOnly && !nets?.length) return;
    const target = lengthMatchTarget.trim() ? parseFloat(lengthMatchTarget) * 10 : undefined;
    const tolerance = lengthMatchTolerance.trim() ? Number(lengthMatchTolerance) * 10 : 10;
    if (!groupFile && !reconstructOnly && (!Number.isFinite(tolerance) || tolerance < 0)) {
      setStatus(uiText('許容差には0以上の数値を指定してください', 'Tolerance must be a nonnegative number'));
      return;
    }
    const run = ++generation.current;
    setLengthMatchBusy(true);
    setStatus(groupFile ? uiText('グループごとに配線を調整中…', 'Tuning signal groups…') : reconstructOnly ? uiText('配線長を保って経路を再構成中…', 'Reconstructing routes at fixed lengths…') : uiText(
      `等長配線を実行中… (${nets ? nets.length : '全ネット'})`,
      `Matching lengths… (${nets ? nets.length : 'all nets'})`,
    ));
    try {
      const groups: unknown = groupFile ? JSON.parse(await groupFile.text()) : undefined;
      if (groupFile && (!Array.isArray(groups) || !groups.length)) {
        throw new Error(uiText('グループの配列が必要です', 'Expected a non-empty array of groups'));
      }
      if (run !== generation.current) return;
      await persistCurrentBoard(); if (run !== generation.current) return;
      if (groupFile) {
        const { result, board } = await compute.current.commit<{ signals_matched: number; groups_matched: number }>(projectId, {
          kind: 'match_lengths', options: { dense_groups: groups },
        });
        if (run !== generation.current) return;
        setLengthMatchResult(null);
        applyServerBoard(board, uiText(
          `${result.groups_matched}グループ、${result.signals_matched}信号を等長化しました`,
          `Matched ${result.signals_matched} signals in ${result.groups_matched} groups`,
        ));
        return;
      }
      if (reconstructOnly) {
        const { result, board } = await compute.current.commit<{ reconstructed: number }>(projectId, {
          kind: 'match_lengths', options: mode === "bezier" ? { nets, bezier: true } : { nets, reconstruct_only: true },
        });
        if (run !== generation.current) return;
        setLengthMatchResult(null);
        if (mode === "bezier" && !result.reconstructed) {
          setStatus(uiText('曲線化できる区間がありません。半円ミアンダと周囲の空きを確認してください。', 'No eligible route. Check semicircular tuning and clearance.'));
          return;
        }
        applyServerBoard(board, uiText(
          `配線長を保って${result.reconstructed}ネットを再構成しました`,
          `Reconstructed ${result.reconstructed} net(s) at fixed lengths`,
        ));
        return;
      }
      const { result, board } = await compute.current.commit<MatchLengthsResult>(projectId, { kind: 'match_lengths', options: { nets, target, tolerance } });
      if (run !== generation.current) return;
      setLengthMatchResult(result);
      applyServerBoard(
        board,
        uiText(
          `等長配線完了: ${result.nets_matched} nets に +${result.traces_added} セグメント追加 (target ${(result.target / 10).toFixed(1)}mm)`,
          `Length matching complete: +${result.traces_added} segments across ${result.nets_matched} net(s) (target ${(result.target / 10).toFixed(1)}mm)`,
        ),
      );
    } catch (error) {
      if (run === generation.current) setStatus(uiText(`等長配線失敗: ${describeFailure('ja', error)}`, `Length matching failed: ${describeFailure('en', error)}`));
    } finally {
      if (run === generation.current) setLengthMatchBusy(false);
    }
  };

  const detectDiffPairs = (): DiffPair[] => {
    const pairs = routingSummary.diff_pairs.map((pair) => ({
      base: pair.base,
      plus: pair.plus,
      minus: pair.minus,
      lenPlus: pair.len_plus,
      lenMinus: pair.len_minus,
    }));
    setDiffPairs(pairs);
    setDiffPairResult(null);
    return pairs;
  };

  const matchDiffPairs = async () => {
    if (diffPairBusy || lengthMatchBusy) return;
    const pairs = diffPairs.length > 0 ? diffPairs : detectDiffPairs();
    const manualNames = diffPairManual.split(',').map((name) => name.trim()).filter(Boolean);
    if (pairs.length === 0 && manualNames.length < 2) {
      setStatus(uiText(
        '差動ペア: ペアが見つかりません（_P/_N など、または手動指定してください）',
        'Diff pairs: none found (name them _P/_N or enter them manually)',
      ));
      return;
    }
    const offset = diffPairOffset.trim() ? (parseFloat(diffPairOffset) || 0) * 10 : 0;
    const tolerance = diffPairTolerance.trim()
      ? Math.max(0.05, parseFloat(diffPairTolerance) || 0.5) * 10
      : 5;
    const run = ++generation.current;
    setDiffPairBusy(true);
    setStatus(uiText(
      `差動ペア等長化を実行中… (${pairs.length || manualNames.length / 2} ペア候補)`,
      `Matching differential pairs… (${pairs.length || manualNames.length / 2} candidate pair(s))`,
    ));
    try {
      await persistCurrentBoard(); if (run !== generation.current) return;
      const computed = await compute.current.commit<{ results: Array<{ base: string; plus: string; minus: string; before_plus: number; after_plus: number; before_minus: number; after_minus: number; traces_added: number }> }>(projectId, { kind: 'match_diff_pairs', options: { manual_names: manualNames, offset, tolerance } });
      if (run !== generation.current) return;
      const data = { ...computed.result, board: computed.board };
      const results: DiffPairMatchResult[] = data.results.map((result) => ({
        base: result.base,
        plus: result.plus,
        minus: result.minus,
        beforePlus: result.before_plus,
        afterPlus: result.after_plus,
        beforeMinus: result.before_minus,
        afterMinus: result.after_minus,
        tracesAdded: result.traces_added,
      }));
      setDiffPairResult(results);
      const totalAdded = results.reduce((sum, result) => sum + result.tracesAdded, 0);
      applyServerBoard(
        data.board,
        uiText(
          `差動ペア等長化完了: ${results.length} ペア, +${totalAdded} セグメント`,
          `Diff-pair matching complete: ${results.length} pair(s), +${totalAdded} segment(s)`,
        ),
      );
      setDiffPairs(results.map((result) => ({
        base: result.base,
        plus: result.plus,
        minus: result.minus,
        lenPlus: result.afterPlus,
        lenMinus: result.afterMinus,
      })));
    } catch (error) {
      if (run === generation.current) setStatus(uiText(`差動ペア等長化失敗: ${describeFailure('ja', error)}`, `Diff-pair matching failed: ${describeFailure('en', error)}`));
    } finally {
      if (run === generation.current) setDiffPairBusy(false);
    }
  };

  return {
    cancelLengthMatching,
    matchLengths,
    lengthMatchBusy,
    lengthMatchNets,
    setLengthMatchNets,
    lengthMatchTarget,
    setLengthMatchTarget,
    lengthMatchTolerance,
    setLengthMatchTolerance,
    lengthMatchResult,
    diffPairs,
    setDiffPairs,
    diffPairManual,
    setDiffPairManual,
    diffPairOffset,
    setDiffPairOffset,
    diffPairTolerance,
    setDiffPairTolerance,
    diffPairBusy,
    diffPairResult,
    detectDiffPairs,
    matchDiffPairs,
  };
}
