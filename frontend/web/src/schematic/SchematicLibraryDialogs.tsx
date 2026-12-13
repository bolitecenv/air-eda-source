import { FootprintMapModal } from './FootprintMapModal';
import { AddPartsModal } from './AddPartsModal';
import type { useFootprintMap } from './useFootprintMap';
import type { SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps, 'availableFootprints' | 'availableSymbols' | 'busy' | 'onCloseAddParts' | 'onSearchKicadFootprints' | 'onSearchSymbols' | 'showAddPartsOverlay' | 'symbolIndex' | 'symbolIndexState'> & {
  footprintMap: Pick<ReturnType<typeof useFootprintMap>, 'modal'>;
  takeSymbolInHand: (key: string) => void;
};

export function SchematicLibraryDialogs(props: Props) {
  const { footprintMap, takeSymbolInHand } = props;
  return <>
    <FootprintMapModal
      {...footprintMap.modal}
      busy={props.busy}
      availableFootprints={props.availableFootprints}
      availableSymbols={props.availableSymbols}
      symbolIndex={props.symbolIndex}
      symbolIndexState={props.symbolIndexState}
      onSearchKicadFootprints={props.onSearchKicadFootprints}
      onSearchSymbols={props.onSearchSymbols}
    />

    <AddPartsModal
      symbolIndex={props.symbolIndex}
      indexState={props.symbolIndexState}
      onSearchSymbols={props.onSearchSymbols}
      open={props.showAddPartsOverlay}
      onClose={props.onCloseAddParts}
      onPlaceSymbolGraphic={takeSymbolInHand}
    />
  </>;
}
