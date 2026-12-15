import type { Viewport } from '../common/useCanvasViewport';
import type { SheetColors } from '../common/sheetColors';
import type { SchematicPageDto } from './types';

const UNITS_PER_MM = 20 / 2.54;

type Props = {
  project?:Partial<import('./types').SchematicProjectDto>|null;
  viewport: Viewport;
  page: SchematicPageDto | null;
  gridStepPx: number;
  sheetColors: SheetColors;
};

export function SchematicCanvasBackground(props: Props) {
  const { viewport, page, gridStepPx, sheetColors } = props;
  return <>
    <defs>
      <pattern id="grid" width={gridStepPx} height={gridStepPx} patternUnits="userSpaceOnUse">
        <path
          d={`M ${gridStepPx} 0 L 0 0 0 ${gridStepPx}`}
          fill="none"
          stroke={sheetColors.grid}
          strokeWidth="1"
        />
      </pattern>
    </defs>
    {/*
        The grid follows the view, so the sheet has no edge to run into.
        It is decoration and must never be what a press lands on: it
        covers the whole viewport, so without this every click on open
        sheet reports the rect as its target rather than the canvas —
        and the wire tool, which only accepts presses on the canvas
        itself, silently ignored all of them. Waypoints could not be
        dropped and a run could not be started beside a pin.
    */}
    <rect
      x={viewport.x}
      y={viewport.y}
      width={viewport.width}
      height={viewport.height}
      fill="url(#grid)"
      pointerEvents="none"
    />
    {/* Paper outline, the way a CAD sheet frames the drawing. */}
    {page ? (() => {
      const w = page.width_mm * UNITS_PER_MM;
      const h = page.height_mm * UNITS_PER_MM;
      const margin = 10 * UNITS_PER_MM;
      return (
        <g className="schematic-page" pointerEvents="none">
          <rect x={0} y={0} width={w} height={h} className="schematic-page-sheet" />
          <rect x={0} y={0} width={w} height={h} className="schematic-page-border" />
          <rect
            x={margin}
            y={margin}
            width={Math.max(0, w - margin * 2)}
            height={Math.max(0, h - margin * 2)}
            className="schematic-page-frame"
          />
          {props.project?.info && <text x={margin+5} y={h-margin-6} className="schematic-page-label">
            {[props.project.name,props.project.info.product_number,props.project.info.revision,props.project.info.author,props.project.info.organization].filter(Boolean).join(' · ')}
          </text>}
          <text x={w - margin - 4} y={h - margin - 6} textAnchor="end" className="schematic-page-label">
            {page.name} · {page.width_mm}×{page.height_mm} mm
          </text>
        </g>
      );
    })() : null}

  </>;
}
