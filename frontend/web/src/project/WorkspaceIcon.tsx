export type IconName =
  | 'account'
  | 'analysis'
  | 'schematic'
  | 'history'
  | 'symbol'
  | 'footprint'
  | 'back'
  | 'logout'
  | 'keyboard'
  | 'star'
  | 'clone'
  | 'invite'
  | 'folder'
  | 'globe'
  | 'team'
  | 'search'
  | 'plus'
  | 'grid'
  | 'list'
  | 'lock'
  | 'upload'
  | 'chevron'
  | 'board'
  | 'refresh'
  | 'download'
  | 'settings'
  | 'trash';
const paths: Record<IconName, React.ReactNode> = {
  account: <><circle cx="12" cy="8" r="3.3"/><path d="M4 21v-2a8 6 0 0 1 16 0v2"/></>,
  analysis: <><path d="M3 20h18M4 17l5-6 4 3 7-10" /><circle cx="9" cy="11" r="1" /></>,
  schematic: <><path d="M3 6h5m8 0h5M3 18h5m8 0h5M5 6v12m14-12v12M8 3h8v6H8zM8 15h8v6H8z" /></>,
  history: <><path d="M3 11a9 9 0 1 1 2 7M3 4v7h7M12 7v5l3 2" /></>,
  symbol: <><path d="M7 5h10v14H7zM3 8h4m-4 8h4m10-8h4m-4 8h4M10 12h4" /></>,
  footprint: <><rect x="7" y="4" width="10" height="16" rx="1" /><path d="M3 6h2m-2 4h2m-2 4h2m-2 4h2M19 6h2m-2 4h2m-2 4h2m-2 4h2" /></>,
  back: <path d="m10 5-7 7 7 7M3 12h18" />,
  logout: <path d="M9 4H4v16h5M9 12h12m-5-5 5 5-5 5" />,
  keyboard: <><rect x="2" y="5" width="20" height="14" rx="2" /><path d="M6 9h1m4 0h1m4 0h1M6 12h1m4 0h1m4 0h1M7 16h10" /></>,
  star: (
    <path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-3-5.6 3 1.1-6.2L3 9.6l6.2-.9z" />
  ),
  clone: (
    <>
      <circle cx="6" cy="5" r="2" />
      <circle cx="6" cy="19" r="2" />
      <circle cx="18" cy="5" r="2" />
      <path d="M6 7v10m12-10v2c0 5-12 1-12 7" />
    </>
  ),
  invite: (
    <>
      <rect x="3" y="5" width="18" height="14" rx="2" />
      <path d="m3 6 9 7 9-7" />
    </>
  ),
  folder: <path d="M3 6h6l2 2h10v12H3zM3 6V4h7l2 2h9v2" />,
  globe: (
    <>
      <circle cx="12" cy="12" r="9" />
      <ellipse cx="12" cy="12" rx="4" ry="9" />
      <path d="M3 12h18" />
    </>
  ),
  team: (
    <>
      <circle cx="9" cy="8" r="3" />
      <path d="M3 20v-3a6 6 0 0 1 12 0v3M16 5a3 3 0 0 1 0 6m2 3a5 5 0 0 1 3 6" />
    </>
  ),
  search: (
    <>
      <circle cx="10" cy="10" r="6" />
      <path d="m15 15 5 5" />
    </>
  ),
  plus: <path d="M12 5v14M5 12h14" />,
  grid: <path d="M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z" />,
  list: <path d="M8 5h13M8 12h13M8 19h13M3 5h1M3 12h1M3 19h1" />,
  lock: (
    <>
      <rect x="5" y="10" width="14" height="11" rx="2" />
      <path d="M8 10V7a4 4 0 0 1 8 0v3M12 14v3" />
    </>
  ),
  upload: <path d="M12 16V3m-5 5 5-5 5 5M4 15v6h16v-6" />,
  chevron: <path d="m9 5 7 7-7 7" />,
  board: (
    <>
      <rect x="3" y="3" width="18" height="18" rx="2" />
      <rect x="8" y="8" width="8" height="8" rx="1" />
      <path d="M10 5v3m4-3v3m-4 8v3m4-3v3M5 10h3m-3 4h3m8-4h3m-3 4h3" />
    </>
  ),
  refresh: <path d="M20 10a8 8 0 1 0-2 8M20 4v6h-6" />,
  download: <path d="M12 3v13m-5-5 5 5 5-5M4 16v5h16v-5" />,
  settings: (
    <>
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.08a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.08a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z" />
    </>
  ),
  trash: (
    <>
      <path d="M3 6h18M8 6V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6" />
      <path d="M10 11v6M14 11v6" />
    </>
  ),
};
export function WorkspaceIcon({
  name,
  size = 18,
}: {
  name: IconName;
  size?: number;
}) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {paths[name]}
    </svg>
  );
}
