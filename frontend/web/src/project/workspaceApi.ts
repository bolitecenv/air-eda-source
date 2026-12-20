import { apiError } from '../common/projectTransfer';
export type Visibility = 'public' | 'private';
export type ProjectSummary = {
  info?: import('../project/ProjectSettings').ProjectInfo;
  id: string;
  name: string;
  component_count: number;
  net_count: number;
  board_part_count: number;
  updated_at: number;
  folder_path?: string | null;
  database_path?: string | null;
  owner_id: string;
  owner_name: string;
  visibility: Visibility;
  team_id: string | null;
  team_name: string | null;
  description: string;
  can_edit: boolean;
  can_manage: boolean;
  star_count: number;
  starred: boolean;
  clone_count: number;
  source: {
    available: boolean;
    id?: string;
    name?: string;
    visibility?: Visibility;
    team_id?: string | null;
  } | null;
};
export async function workspaceApi<T>(
  path: string,
  init?: RequestInit,
): Promise<T> {
  const response = await fetch(path, init);
  if (response.status === 401) window.dispatchEvent(new Event('air-auth-expired'));
  if (!response.ok) throw await apiError(response);
  return response.json() as Promise<T>;
}
export function jsonRequest(method: string, body: unknown): RequestInit {
  return {
    method,
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  };
}
