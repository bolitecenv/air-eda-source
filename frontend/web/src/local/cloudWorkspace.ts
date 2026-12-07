import type { UpdateAction, UpdateState } from './DesktopUpdates';
export type Link = { remote: string; author?: string; fork: boolean; source?: {remote: string; author: string} };
export type CloudState = { connected: boolean; origin: string; links: Record<string, Link>; sources: Record<string,{remote:string; author:string}> };
type Action = 'status'|'login'|'logout'|'mine'|'public'|'pull'|'push'|'publish'|'copy'|'checkout'|'web'|'preview'|'library-components'|'library-footprints'|'library-symbol'|'library-footprint'|'library-models'|'library-model-file';
declare global {
  interface Window { airDesktop?: {
    update: (action: UpdateAction) => Promise<UpdateState>;
    onUpdate: (callback: (state: UpdateState) => void) => () => void;
    onUpdateOpen: (callback: () => void) => () => void;
    workspace: (action: Action, id?: string | number) => Promise<unknown> } }
}
export function cloudCall<T>(action: Action, id?: string | number): Promise<T> {
  if (!window.airDesktop) throw new Error('デスクトップ版で開いてください。');
  return window.airDesktop.workspace(action,id) as Promise<T>;
}
