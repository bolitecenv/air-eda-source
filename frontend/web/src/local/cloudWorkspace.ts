export type Link = { remote: string; author?: string; fork: boolean; source?: {remote: string; author: string} };
export type CloudState = { connected: boolean; origin: string; links: Record<string, Link> };
type Action = 'status'|'login'|'logout'|'mine'|'public'|'pull'|'push'|'publish'|'copy'|'checkout'|'web';
declare global {
  interface Window { airDesktop?: { workspace: (action: Action, id?: string) => Promise<unknown> } }
}
export function cloudCall<T>(action: Action, id?: string): Promise<T> {
  if (!window.airDesktop) throw new Error('デスクトップ版で開いてください。');
  return window.airDesktop.workspace(action,id) as Promise<T>;
}
