import type { IconName } from './WorkspaceIcon';
import { WorkspaceIcon } from './WorkspaceIcon';

export type NavPage = 'main' | 'bom' | 'schematic' | 'pcb' | 'analysis' | 'versions' | 'symbol-library' | 'footprint-library';
export const PAGE_TITLES: Record<NavPage, string> = {
  main: '概要', bom: 'BOM', schematic: 'Schematic', pcb: 'PCB', analysis: '解析', versions: '保存版',
  'symbol-library': 'Symbols', 'footprint-library': 'Footprints',
};
const links: Array<{ page: NavPage; icon: IconName; description: string }> = [
  { page: 'main', icon: 'folder', description: 'プロジェクトの概要' },
  { page: 'schematic', icon: 'schematic', description: '回路図を開く' },
  { page: 'pcb', icon: 'board', description: '基板を開く' },
  { page: 'analysis', icon: 'analysis', description: '基板上で解析結果を見る' },
  { page: 'bom', icon: 'list', description: '部品表・製造データ' },
  { page: 'versions', icon: 'history', description: '保存版・比較・ダウンロード' },
  { page: 'symbol-library', icon: 'symbol', description: 'シンボルライブラリー' },
  { page: 'footprint-library', icon: 'footprint', description: 'フットプリントライブラリー' },
];

export function ProjectNavigation({ activePage, onSelectPage, readOnly = false }: {
  readOnly?: boolean;
  activePage: NavPage;
  onSelectPage: (page: NavPage) => void;
}) {
  return <nav className="project-page-nav project-light" aria-label="ページ">
    {links.map(({ page, icon, description }) => <button
      key={page} type="button" className={`project-page-link ${activePage === page ? 'is-active' : ''} ${page === 'symbol-library' ? 'project-library-start' : ''}`}
      aria-current={activePage === page ? 'page' : undefined} aria-label={PAGE_TITLES[page]} title={`${PAGE_TITLES[page]}: ${description}`}
      disabled={readOnly && ['analysis', 'symbol-library', 'footprint-library'].includes(page)}
      onClick={() => onSelectPage(page)}
    ><WorkspaceIcon name={icon} /><span>{PAGE_TITLES[page]}</span></button>)}
  </nav>;
}
