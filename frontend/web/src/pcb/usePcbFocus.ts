import { useEffect, useState, type Dispatch, type SetStateAction } from 'react';
import type { Viewport } from '../common/useCanvasViewport';
import type { usePcbController } from './usePcbController';
import type { PcbWorkspaceProps } from './workspaceTypes';

type Options = Pick<PcbWorkspaceProps, 'focusRequest' | 'onFocusHandled'> & {
  controller: Pick<ReturnType<typeof usePcbController>, 'partWorldBounds' | 'parts' | 'selectItems' | 'traces' | 'vias'>;
  setViewport: Dispatch<SetStateAction<Viewport>>;
};

/** Select, frame, and pulse cross-probe targets once their board geometry is available. */
export function usePcbFocus({ controller, focusRequest, onFocusHandled, setViewport }: Options) {
  // Cross-probe from the schematic: select, frame and pulse the parts.
  const [crossProbe, setCrossProbe] = useState<{ partIds: string[]; nonce: number } | null>(null);
  const pcbFocusRequest = focusRequest;
  const onPcbFocusHandled = onFocusHandled;
  useEffect(() => {
    if (!pcbFocusRequest) return;
    const targets = controller.parts.filter((part) => pcbFocusRequest.partIds.includes(part.id));
    const copper = (pcbFocusRequest.items ?? []).filter((item) => item.kind === 'trace' ? controller.traces.some((t) => t.id === item.id) : controller.vias.some((v) => v.id === item.id));
    if (targets.length === 0 && copper.length === 0) return; // the board is still loading
    controller.selectItems([...targets.map((part) => ({ kind: 'part' as const, id: part.id })), ...copper]);
    const boxes = targets.map((part) => controller.partWorldBounds(part));
    for (const item of copper) {
      if (item.kind === 'trace') {
        const trace = controller.traces.find((t) => t.id === item.id)!;
        boxes.push({ x1: Math.min(trace.x1, trace.x2), y1: Math.min(trace.y1, trace.y2), x2: Math.max(trace.x1, trace.x2), y2: Math.max(trace.y1, trace.y2) });
      } else {
        const via = controller.vias.find((v) => v.id === item.id)!;
        boxes.push({ x1: via.x, y1: via.y, x2: via.x, y2: via.y });
      }
    }
    const x1 = Math.min(...boxes.map((box) => box.x1));
    const y1 = Math.min(...boxes.map((box) => box.y1));
    const x2 = Math.max(...boxes.map((box) => box.x2));
    const y2 = Math.max(...boxes.map((box) => box.y2));
    setViewport((previous) => {
      // Frame every target with room around it; never zoom out a closer view
      // of a single small part more than it needs.
      const aspect = previous.height / previous.width;
      const width = Math.min(previous.width, Math.max(400, (x2 - x1) * 3, ((y2 - y1) * 3) / aspect));
      const height = width * aspect;
      return { ...previous, x: (x1 + x2) / 2 - width / 2, y: (y1 + y2) / 2 - height / 2, width, height };
    });
    setCrossProbe({ partIds: targets.map((part) => part.id), nonce: pcbFocusRequest.nonce });
    onPcbFocusHandled?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pcbFocusRequest, controller.parts, controller.traces, controller.vias]);
  useEffect(() => {
    if (!crossProbe) return;
    const timer = window.setTimeout(() => setCrossProbe(null), 2400);
    return () => window.clearTimeout(timer);
  }, [crossProbe]);

  return crossProbe;
}
