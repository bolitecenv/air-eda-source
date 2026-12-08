import { SheetAnnotation } from './SheetAnnotation';
import type { MouseEvent } from 'react';
import type { SchematicPoint } from './types';
import type { useSheetAnnotations } from './useSheetAnnotations';
import type { ToolMode } from './schematicInteractionHelpers';
import type { SchematicSelectionFilter, SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps, 'canEditLayout'> & {
  selectedWireKeys: string[];
  wireOrigins?: Record<string, SchematicPoint>;
  annotationTools: Pick<ReturnType<typeof useSheetAnnotations>,
    'annotations' | 'selectedAnnotationId' | 'pickAnnotation' | 'beginAnnotationDrag' | 'editTextAnnotation'>;
  selectionFilter: Pick<SchematicSelectionFilter, 'annotations'>;
  toolMode: ToolMode;
  rawCanvasPoint: (event: MouseEvent<SVGElement>) => SchematicPoint | null;
};

export function SchematicAnnotations(props: Props) {
  const { annotationTools, selectionFilter, toolMode, rawCanvasPoint } = props;
  const {
    annotations, selectedAnnotationId, pickAnnotation, beginAnnotationDrag, editTextAnnotation,
  } = annotationTools;
  return <>
    {/*
        Rectangles and notes are drawn last for the same reason the net
        labels are: SVG hit-testing follows paint order, so anything
        drawn before the symbols cannot be picked up where it overlaps
        one. A rectangle has no fill, so the parts it is drawn around
        stay clickable through it.
    */}
    {Object.entries(annotations).map(([id, annotation]) => (
      <SheetAnnotation
        key={id}
        id={id}
        annotation={annotation}
        wireOrigin={props.wireOrigins?.[id]}
        selected={selectedAnnotationId === id || (selectionFilter.annotations && props.selectedWireKeys.includes(`loose:${id}`))}
        pickable={
          selectionFilter.annotations
          && (toolMode === 'select' || toolMode === 'move' || toolMode === 'delete')
        }
        canEditLayout={props.canEditLayout}
        toolMode={toolMode}
        rawCanvasPoint={rawCanvasPoint}
        onPick={pickAnnotation}
        onBeginDrag={beginAnnotationDrag}
        onEditText={editTextAnnotation}
      />
    ))}

  </>;
}
