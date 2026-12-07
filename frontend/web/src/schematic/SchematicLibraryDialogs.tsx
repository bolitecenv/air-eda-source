import { NetlistOverlay } from './NetlistOverlay';
import { FootprintMapModal } from './FootprintMapModal';
import { AddPartsModal } from './AddPartsModal';
import type { useFootprintMap } from './useFootprintMap';
import type { useSchematicNetlist } from './useSchematicNetlist';
import type { SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps, 'availableFootprints' | 'availableSymbols' | 'busy' | 'onCloseAddParts' | 'onSearchKicadFootprints' | 'onSearchSymbols' | 'showAddPartsOverlay' | 'symbolIndex' | 'symbolIndexState'>
  & ReturnType<typeof useSchematicNetlist> & {
    footprintMap: Pick<ReturnType<typeof useFootprintMap>, 'modal'>;
    showNetlistOverlay: boolean;
    setShowNetlistOverlay: (open: boolean) => void;
    takeSymbolInHand: (key: string) => void;
  };

export function SchematicLibraryDialogs(props: Props) {
  const {
    footprintMap, showNetlistOverlay, setShowNetlistOverlay, netlistEntries, openedNetNames,
    toggleNetOpen, takeSymbolInHand,
  } = props;
  return <>
    <NetlistOverlay
      open={showNetlistOverlay}
      entries={netlistEntries}
      openedNames={openedNetNames}
      onClose={() => setShowNetlistOverlay(false)}
      onToggleOpen={toggleNetOpen}
    />

    <FootprintMapModal
      {...footprintMap.modal}
      busy={props.busy}
      availableFootprints={props.availableFootprints}
      availableSymbols={props.availableSymbols}
      onSearchKicadFootprints={props.onSearchKicadFootprints}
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
