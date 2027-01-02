import { useText } from '../common/language';
import type { IconName } from './WorkspaceIcon';
import { WorkspaceIcon } from './WorkspaceIcon';

export type NavPage = 'main' | 'bom' | 'schematic' | 'pcb' | 'analysis' | 'versions' | 'symbol-library' | 'footprint-library';
export const PAGE_TITLES: Record<NavPage, string> = {
  main: '概要', bom: 'BOM', schematic: 'Schematic', pcb: 'PCB', analysis: '解析', versions: '保存版',
  'symbol-library': 'Symbols', 'footprint-library': 'Footprints',
};

export function ProjectNavigation({ activePage, onSelectPage, readOnly = false, designOnly = false }: {
  designOnly?: boolean;
  readOnly?: boolean;
  activePage: NavPage;
  onSelectPage: (page: NavPage) => void;
}) {
  const uiText = useText();
  const links: Array<{ page: NavPage; icon: IconName; description: string }> = [
    { page: 'main', icon: 'folder', description: uiText('ui.project_overview') },
    { page: 'schematic', icon: 'schematic', description: uiText('ui.open_schematic') },
    { page: 'pcb', icon: 'board', description: uiText('ui.open_board') },
    { page: 'analysis', icon: 'analysis', description: uiText('ui.view_analysis_results_on_the_board') },
    { page: 'bom', icon: 'list', description: uiText('ui.bill_of_materials_and_manufacturing_data') },
    { page: 'versions', icon: 'history', description: uiText('ui.versions_comparisons_and_downloads') },
    { page: 'symbol-library', icon: 'symbol', description: uiText('ui.symbol_library') },
    { page: 'footprint-library', icon: 'footprint', description: uiText('ui.footprint_library') },
  ];
  const titles = {
    ...PAGE_TITLES,
    main: uiText('ui.overview'),
    schematic: uiText('ui.schematic'),
    pcb: 'PCB',
    analysis: uiText('ui.analysis'),
    bom: uiText('ui.bom'),
    versions: uiText('ui.versions'),
    'symbol-library': uiText('ui.symbols'),
    'footprint-library': uiText('ui.footprints'),
  };
  return <nav className="project-page-nav project-light" aria-label={uiText('ui.pages')}>
    {links.filter(({ page }) => !designOnly || page === 'schematic' || page === 'pcb').map(({ page, icon, description }) => <button
      key={page} type="button" className={`project-page-link ${activePage === page ? 'is-active' : ''} ${page === 'symbol-library' ? 'project-library-start' : ''}`}
      aria-current={activePage === page ? 'page' : undefined} aria-label={titles[page]} title={`${titles[page]}: ${description}`}
      disabled={readOnly && ['analysis', 'symbol-library', 'footprint-library'].includes(page)}
      onClick={() => onSelectPage(page)}
    ><WorkspaceIcon name={icon} /><span>{titles[page]}</span></button>)}
  </nav>;
}
