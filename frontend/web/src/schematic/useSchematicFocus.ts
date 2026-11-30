import { useEffect, useState, type Dispatch, type SetStateAction } from 'react';
import type { Viewport } from '../common/useCanvasViewport';
import type { useSymbolGeometry } from './useSymbolGeometry';
import type { SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps,
  | 'focusRequest' | 'onFocusHandled' | 'componentPositions'
  | 'onSelectNetLine' | 'onSelectComponents' | 'onSelectComponent'
>;

export function useSchematicFocus(
  props: Props,
  componentRenderEntries: ReturnType<typeof useSymbolGeometry>['entries'],
  setViewport: Dispatch<SetStateAction<Viewport>>,
) {
  // The cross-probed part, pulsed for a moment after the jump.
  const [crossProbeKey, setCrossProbeKey] = useState<{ instanceKey: string; nonce: number } | null>(null);
  const focusRequest = props.focusRequest;
  const onFocusHandled = props.onFocusHandled;
  useEffect(() => {
    if (!focusRequest) return;
    const entry = componentRenderEntries.find((item) => item.component.id === focusRequest.componentId);
    if (!entry) return; // the sheet's components are still loading
    const point = props.componentPositions[entry.instanceKey] ?? props.componentPositions[entry.component.id];
    props.onSelectNetLine(null);
    props.onSelectComponents([entry.instanceKey]);
    props.onSelectComponent(entry.instanceKey);
    if (point) {
      const cx = point.x + entry.layout.cx;
      const cy = point.y + entry.layout.cy;
      setViewport((previous) => {
        // Close enough that the part reads, without zooming out a close view.
        const width = Math.min(previous.width, Math.max(700, entry.layout.width * 10));
        const height = previous.height * (width / previous.width);
        return { ...previous, x: cx - width / 2, y: cy - height / 2, width, height };
      });
    }
    setCrossProbeKey({ instanceKey: entry.instanceKey, nonce: focusRequest.nonce });
    onFocusHandled?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focusRequest, componentRenderEntries, props.componentPositions]);
  useEffect(() => {
    if (!crossProbeKey) return;
    const timer = window.setTimeout(() => setCrossProbeKey(null), 2400);
    return () => window.clearTimeout(timer);
  }, [crossProbeKey]);

  return crossProbeKey;
}
