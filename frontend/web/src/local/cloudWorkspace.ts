import type { UpdateAction, UpdateState } from './DesktopUpdates';
export type HomeTheme = 'porcelain' | 'graphite';
export type ProjectTeam = { id: string; name: string; role: 'owner' | 'editor' | 'viewer' };
export type Link = { teamId?: string; remote: string; author?: string; fork: boolean; source?: {remote: string; author: string}; syncedAt?: number };
export type CloudState = { connected: boolean; accountName?: string; origin: string; links: Record<string, Link>; sources: Record<string,{remote:string; author:string}> };
export type CloudSyncStateKind = 'unlinked' | 'synced' | 'local-ahead' | 'remote-ahead' | 'conflict' | 'offline' | 'remote-missing';
export type CloudSyncStateResult = {
  state: CloudSyncStateKind;
  linked: boolean;
  remote?: string;
  teamId?: string;
  localHash?: string;
  remoteHash?: string;
  syncedAt?: number;
  error?: string;
};
export type CloudSyncActionResult = {
  action: 'noop' | 'pushed' | 'pulled' | 'conflict';
  state: 'synced' | 'conflict';
  syncedAt?: number;
  url?: string;
  remote?: string;
  copyId?: string;
};
export type CloudOpenRemoteResult = {
  id: string;
  syncStatus: 'checked-out' | 'synced' | 'pulled' | 'local-ahead' | 'conflict';
  reused: boolean;
};
type Action = 'part-list'|'part-detail'|'part-save'|'part-publish'|'teams'|'team-projects'|'team-checkout'|'push-team'|'status'|'login'|'logout'|'mine'|'public'|'pull'|'push'|'publish'|'copy'|'checkout'|'open-remote'|'open-team-remote'|'sync-state'|'sync'|'resolve-conflict'|'web'|'preview'|'delete-remote'|'unlink-local'|'library-components'|'library-footprints'|'library-symbol'|'library-footprint'|'library-models'|'library-model-file'|'model-publish'|'model-sync-from-cloud';
declare global {
  interface Window { airDesktop?: {
    displayLanguage?: (language?: import('../common/messages').Language) => Promise<import('../common/messages').Language | undefined>;
    homeTheme?: (theme?: HomeTheme) => Promise<HomeTheme>;
    onHomeThemeChange?: (callback: (theme: HomeTheme) => void) => () => void;
    update: (action: UpdateAction) => Promise<UpdateState>;
    onUpdate: (callback: (state: UpdateState) => void) => () => void;
    onUpdateOpen: (callback: () => void) => () => void;
    onMenuAction?: (callback: (action: 'new-project' | 'open-project' | 'go-home' | 'zoom-in' | 'zoom-out' | 'zoom-fit') => void) => () => void;
    onOpenZip?: (callback: (payload: { name: string; bytes: Uint8Array }) => void) => () => void;
    onOpenFolder?: (callback: (folderPath: string) => void) => () => void;
    onToast?: (callback: (message: string) => void) => () => void;
    saveZip?: (filename: string, bytes: Uint8Array) => Promise<{ saved: boolean; path?: string }>;
    pickFolder?: (options?: { title?: string; create?: boolean }) => Promise<string | null>;
    revealPath?: (targetPath: string) => Promise<boolean>;
    workspace: (action: Action, id?: string | number | Record<string, unknown>, teamId?: string) => Promise<unknown> } }
}
export function cloudCall<T>(action: Action, id?: string | number | Record<string, unknown>, teamId?: string): Promise<T> {
  if (!window.airDesktop) throw new Error('デスクトップ版で開いてください。');
  return window.airDesktop.workspace(action,id,teamId) as Promise<T>;
}
