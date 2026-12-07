import type { UpdateAction, UpdateState } from './DesktopUpdates';
export type HomeTheme = 'porcelain' | 'graphite';
export type ProjectTeam = { id: string; name: string; role: 'owner' | 'editor' | 'viewer' };
export type Link = { teamId?: string; remote: string; author?: string; fork: boolean; source?: {remote: string; author: string} };
export type CloudState = { connected: boolean; accountName?: string; origin: string; links: Record<string, Link>; sources: Record<string,{remote:string; author:string}> };
type Action = 'part-list'|'part-detail'|'part-save'|'part-publish'|'teams'|'team-projects'|'team-checkout'|'push-team'|'status'|'login'|'logout'|'mine'|'public'|'pull'|'push'|'publish'|'copy'|'checkout'|'web'|'preview'|'library-components'|'library-footprints'|'library-symbol'|'library-footprint'|'library-models'|'library-model-file';
declare global {
  interface Window { airDesktop?: {
    homeTheme?: (theme?: HomeTheme) => Promise<HomeTheme>;
    update: (action: UpdateAction) => Promise<UpdateState>;
    onUpdate: (callback: (state: UpdateState) => void) => () => void;
    onUpdateOpen: (callback: () => void) => () => void;
    workspace: (action: Action, id?: string | number | Record<string, unknown>, teamId?: string) => Promise<unknown> } }
}
export function cloudCall<T>(action: Action, id?: string | number | Record<string, unknown>, teamId?: string): Promise<T> {
  if (!window.airDesktop) throw new Error('デスクトップ版で開いてください。');
  return window.airDesktop.workspace(action,id,teamId) as Promise<T>;
}
