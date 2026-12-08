import { useText } from '../common/language';
import type { IconName } from './WorkspaceIcon';
import { WorkspaceIcon } from './WorkspaceIcon';

export type NavPage = 'main' | 'bom' | 'schematic' | 'pcb' | 'analysis' | 'versions' | 'symbol-library' | 'footprint-library';
export const PAGE_TITLES: Record<NavPage, string> = {
  main: '概要', bom: 'BOM', schematic: 'Schematic', pcb: 'PCB', analysis: '解析', versions: '保存版',
  'symbol-library': 'Symbols', 'footprint-library': 'Footprints',
};

export function ProjectNavigation({ activePage, onSelectPage, readOnly = false }: {
  readOnly?: boolean;
  activePage: NavPage;
  onSelectPage: (page: NavPage) => void;
}) {
  const uiText = useText();
  const links: Array<{ page: NavPage; icon: IconName; description: string }> = [
    { page: 'main', icon: 'folder', description: uiText('プロジェクトの概要', 'Project overview') },
    { page: 'schematic', icon: 'schematic', description: uiText('回路図を開く', 'Open schematic') },
    { page: 'pcb', icon: 'board', description: uiText('基板を開く', 'Open board') },
    { page: 'analysis', icon: 'analysis', description: uiText('基板上で解析結果を見る', 'View analysis results on the board') },
    { page: 'bom', icon: 'list', description: uiText('部品表・製造データ', 'Bill of materials and manufacturing data') },
    { page: 'versions', icon: 'history', description: uiText('保存版・比較・ダウンロード', 'Versions, comparisons and downloads') },
    { page: 'symbol-library', icon: 'symbol', description: uiText('シンボルライブラリー', 'Symbol library') },
    { page: 'footprint-library', icon: 'footprint', description: uiText('フットプリントライブラリー', 'Footprint library') },
  ];
  const titles = {
    ...PAGE_TITLES,
    main: uiText('概要', 'Overview'),
    schematic: uiText('回路図', 'Schematic'),
    pcb: 'PCB',
    analysis: uiText('解析', 'Analysis'),
    bom: uiText('部品表', 'BOM'),
    versions: uiText('保存版', 'Versions'),
    'symbol-library': uiText('シンボル', 'Symbols'),
    'footprint-library': uiText('フットプリント', 'Footprints'),
  };
  return <nav className="project-page-nav project-light" aria-label={uiText('ページ', 'Pages')}>
    {links.map(({ page, icon, description }) => <button
      key={page} type="button" className={`project-page-link ${activePage === page ? 'is-active' : ''} ${page === 'symbol-library' ? 'project-library-start' : ''}`}
      aria-current={activePage === page ? 'page' : undefined} aria-label={titles[page]} title={`${titles[page]}: ${description}`}
      disabled={readOnly && ['analysis', 'symbol-library', 'footprint-library'].includes(page)}
      onClick={() => onSelectPage(page)}
    ><WorkspaceIcon name={icon} /><span>{titles[page]}</span></button>)}
  </nav>;
}
