import { modulePortMarkerPath, truncateLabel } from './schematicHelpers';
import type { ToolMode } from './schematicInteractionHelpers';
import { parseSymbolRef, renderSymbolGhost } from './symbolGraphics';
import type { useSchematicPlacementTools } from './useSchematicPlacementTools';
import type { useCanvasInteraction } from './useCanvasInteraction';
import type { SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps, 'placingModule' | 'symbolGraphics'> & {
  toolMode: ToolMode;
  placingSymbol: ReturnType<typeof useSchematicPlacementTools>['placingSymbol'];
  placingHierLabelName: string | null;
  snapCursorPoint: ReturnType<typeof useCanvasInteraction>['snapCursorPoint'];
  rectDraft: ReturnType<typeof useCanvasInteraction>['rectDraft'];
};

export function SchematicPlacementPreview(props: Props) {
  const { toolMode, placingSymbol, placingHierLabelName, snapCursorPoint, rectDraft } = props;
  const draftX = rectDraft ? Math.min(rectDraft.x1, rectDraft.x2) : 0;
  const draftY = rectDraft ? Math.min(rectDraft.y1, rectDraft.y2) : 0;
  const draftW = rectDraft ? Math.abs(rectDraft.x2 - rectDraft.x1) : 0;
  const draftH = rectDraft ? Math.abs(rectDraft.y2 - rectDraft.y1) : 0;

  return <>
    {/* The part in hand, drawn where it would land. */}
    {placingSymbol && snapCursorPoint ? (() => {
      const { base } = parseSymbolRef(placingSymbol.key);
      const graphic = props.symbolGraphics[base] ?? props.symbolGraphics[placingSymbol.key] ?? null;
      return (
        <g className="schematic-place-ghost" pointerEvents="none">
          {renderSymbolGhost(graphic, snapCursorPoint.x, snapCursorPoint.y, 72) ?? (
            <rect
              className="schematic-place-ghost-box"
              x={snapCursorPoint.x - 36}
              y={snapCursorPoint.y - 24}
              width={72}
              height={48}
              rx="4"
            />
          )}
          <text x={snapCursorPoint.x} y={snapCursorPoint.y + 52} textAnchor="middle">
            {truncateLabel(placingSymbol.label, 28)}
          </text>
        </g>
      );
    })() : null}

    {/* The new module in hand, drawn where it would land — same box
        and labels as a placed instance, so what lands looks like
        what was previewed.
    */}
    {props.placingModule && snapCursorPoint ? (() => {
      const width = 180;
      const height = 80;
      const x = snapCursorPoint.x - width / 2;
      const y = snapCursorPoint.y - height / 2;
      return (
        <g className="schematic-place-ghost module-instance-symbol" pointerEvents="none">
          <rect x={x} y={y} width={width} height={height} rx="4" />
          <text x={x + 10} y={y + 18} className="module-instance-ref">
            {truncateLabel(props.placingModule.refdes, 12)}
          </text>
          <text x={x + width - 10} y={y + 18} textAnchor="end" className="module-instance-name">
            {truncateLabel(props.placingModule.moduleName, 18)}
          </text>
        </g>
      );
    })() : null}

    {/* The named port in hand, drawn where it would land — the same
        arrow glyph and connection dot a placed terminal uses, so the
        preview and the result look like the same object. The pin it
        would connect to is ringed and led to, so the drop is aimed
        rather than guessed.
    */}
    {placingHierLabelName && snapCursorPoint ? (
      <g className="schematic-place-ghost module-port-terminal" pointerEvents="none">
        <path
          d={modulePortMarkerPath(snapCursorPoint.x, snapCursorPoint.y, 'left', 'input')}
          className="module-port-direction"
        />
        <circle
          cx={snapCursorPoint.x}
          cy={snapCursorPoint.y}
          r={3.2}
          className="module-port-anchor module-port-anchor-open"
        />
        <text x={snapCursorPoint.x + 14} y={snapCursorPoint.y - 8} textAnchor="start">
          {truncateLabel(placingHierLabelName, 20)}
        </text>
      </g>
    ) : null}

    {rectDraft ? (
      toolMode === 'module' ? (
        <g className="schematic-module-draft" pointerEvents="none">
          <rect
            x={draftX}
            y={draftY}
            width={draftW}
            height={draftH}
            rx="4"
            className="schematic-module-draft-rect"
          />
          {draftW >= 24 && draftH >= 20 ? (
            <text x={draftX + 10} y={draftY + 18} className="schematic-module-draft-label">
              {`Module (${Math.round(Math.max(180, draftW))}×${Math.round(Math.max(80, draftH))})`}
            </text>
          ) : null}
        </g>
      ) : (
        <rect
          x={draftX}
          y={draftY}
          width={draftW}
          height={draftH}
          className="schematic-annotation-preview"
          pointerEvents="none"
        />
      )
    ) : null}

  </>;
}
