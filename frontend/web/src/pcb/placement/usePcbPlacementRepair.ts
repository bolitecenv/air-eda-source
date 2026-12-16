import { describeFailure } from '../../common/messages';
import { useText } from '../../common/language';
import { useEffect, useRef, useState } from 'react';
import { LocalBoardCompute } from '../compute/localBoardCompute';
import type { BoardDto } from '../boardSync';
import type { PcbPart } from '../types';
/** Preview a selected placement change and its replacement copper atomically. */
export function usePcbPlacementRepair({ projectId, revision, parts, selectedPartIds, persistCurrentBoard, applyServerBoard, setStatus }: {
  projectId: string; revision: unknown; parts: readonly PcbPart[]; selectedPartIds: readonly string[];
  persistCurrentBoard(): Promise<BoardDto>; applyServerBoard(board: BoardDto, status: string): void; setStatus(status: string): void;
}) {
  const uiText = useText();
  const client = useRef(new LocalBoardCompute()); const generation = useRef(0);
  const [repairDx, setRepairDx] = useState('0'); const [repairDy, setRepairDy] = useState('0');
  const [repairMode, setRepairMode] = useState<'move_repair' | 'placement_route'>('move_repair');
  const [repairBusy, setRepairBusy] = useState(false);
  const [repairPlan, setRepairPlan] = useState<Awaited<ReturnType<LocalBoardCompute['plan']>> | null>(null);
  const selectionKey = selectedPartIds.join('|');
  const cancelPlacementRepair = () => { generation.current++; client.current.cancel(); setRepairPlan(null); setRepairBusy(false); };
  useEffect(() => { cancelPlacementRepair(); }, [projectId, selectionKey, repairDx, repairDy, repairMode]);
  useEffect(() => { setRepairPlan(null); }, [revision]);
  useEffect(() => () => { generation.current++; client.current.dispose(); }, []);
  const previewPlacementRepair = async () => {
    if (repairBusy) return;
    const dx = Number(repairDx) * 10, dy = Number(repairDy) * 10;
    const selected = parts.filter(p => selectedPartIds.includes(p.id));
    if (!selected.length || !Number.isFinite(dx) || !Number.isFinite(dy) || (dx === 0 && dy === 0)) { setStatus(uiText('ui.select_parts_and_specify_an_offset')); return; }
    const run = ++generation.current; setRepairBusy(true); setRepairPlan(null); setStatus(uiText('ui.calculating_placement_and_routing'));
    try {
      await persistCurrentBoard(); if (run !== generation.current) return;
      const operations = selected.map(p => ({ op: 'move_part', part_id: p.id, x: p.x + dx, y: p.y + dy }));
      const plan = await client.current.plan(projectId, { kind: repairMode, options: { operations, repair: true, max_iterations: 1 } }, p => {
        if (run === generation.current) setStatus(uiText('ui.calculating_placement_and_routing_0_1', p.routed, p.total_conns));
      });
      if (run !== generation.current) return;
      setRepairPlan(plan); setStatus(plan.preview.candidate_id ? uiText('ui.placement_and_routing_are_ready_to_apply') : uiText('ui.no_applicable_placement_and_routing_plan_was'));
    } catch (error) { if (run === generation.current) setStatus(uiText('ui.placement_and_routing_failed_0', (locale: import('../../common/messages').Language) => [describeFailure(locale, error)])); }
    finally { if (run === generation.current) setRepairBusy(false); }
  };
  const applyPlacementRepair = async () => {
    if (!repairPlan || repairBusy) return;
    const run = generation.current; setRepairBusy(true);
    try { const { board } = await client.current.apply(repairPlan); if (run === generation.current) { applyServerBoard(board, uiText('ui.updated_placement_and_routing')); setRepairPlan(null); } }
    catch (error) { if (run === generation.current) setStatus(uiText('ui.could_not_save_placement_and_routing_0', (locale: import('../../common/messages').Language) => [describeFailure(locale, error)])); }
    finally { if (run === generation.current) setRepairBusy(false); }
  };
  const repairPreviewTraces = (repairPlan?.output.operations ?? []).flatMap(op => {
    const value = op as { op: string; trace?: { x1: number; y1: number; x2: number; y2: number; width: number; layer: string; net_name?: string } };
    return value.op === 'add_trace' && value.trace ? [{ ...value.trace, netName: value.trace.net_name }] : [];
  });
  const repairPreviewMoves = (repairPlan?.output.operations ?? []).flatMap(op => {
    const value = op as { op: string; part_id?: string; x?: number; y?: number };
    return value.op === 'move_part' ? [{ refdes: parts.find(p => p.id === value.part_id)?.refdes ?? value.part_id, x: value.x, y: value.y }] : [];
  });
  return { repairPreviewTraces, repairPreviewMoves, repairDx, setRepairDx, repairDy, setRepairDy, repairMode, setRepairMode, repairBusy, repairPlan, previewPlacementRepair, applyPlacementRepair, cancelPlacementRepair };
}
