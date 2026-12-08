import type { BoardDto } from '../pcb/boardSync';
import type { ProjectDto } from './projectModel';

const header = 'x-air-pcb-context';
const contexts = new WeakMap<BoardDto, string>();

export function snapshotHeaders(board?: BoardDto): Record<string, string> {
  const tag = board && contexts.get(board);
  return tag ? { [header]: tag } : {};
}

// The final digest represents board lettering. All preceding digests cover
// placement, copper, schematic, library and every other project property.
export function sameBoardContext(a?: BoardDto, b?: BoardDto): boolean {
  const left = a && contexts.get(a);
  const right = b && contexts.get(b);
  return !!left && !!right && left.slice(0, left.lastIndexOf('.')) === right.slice(0, right.lastIndexOf('.'));
}

const fields = ['parts', 'traces', 'vias', 'zones', 'net_settings', 'texts'] as const;
export type BoardNotice = { tag: string; fields: Partial<BoardDto> };

// A notice can replace a collection only if every omitted collection and the
// rest of the project match the receiver. A gap falls back to a project read.
function mergeFields<T extends BoardDto>(base: T | undefined, notice: BoardNotice): T | null {
  if (!base || typeof notice.tag !== 'string' || !notice.fields) return null;
  const before = contexts.get(base)?.split('.');
  const after = notice.tag.split('.');
  if (before?.length !== fields.length + 1 || after.length !== before.length || before[0] !== after[0]) return null;
  if (Object.keys(notice.fields).some(key => !fields.some(field => field === key))) return null;
  for (const [index, field] of fields.entries()) {
    if (field in notice.fields) {
      if (!Array.isArray(notice.fields[field])) return null;
    } else if (before[index + 1] !== after[index + 1]) return null;
  }
  const board = { ...base, ...notice.fields };
  contexts.set(board, notice.tag);
  return board;
}

export function applyBoardNotice(base: ProjectDto | null | undefined, notice: BoardNotice): ProjectDto | null {
  const board = mergeFields(base?.board, notice);
  return base && board ? { ...base, board } : null;
}

type Snapshot = ProjectDto | { board_fields: Partial<BoardDto> };

function readFields<T extends BoardDto>(response: Response, fields: Partial<BoardDto>, base?: T): T {
  const board = mergeFields(base, { tag: response.headers.get(header) ?? '', fields });
  if (!board) throw new Error('PCB snapshot expired');
  return board;
}

function rememberFull(response: Response, data: ProjectDto) {
  const tag = response.headers.get(header);
  if (tag && data.board) contexts.set(data.board, tag);
  return data;
}

export async function readBoardSnapshot(response: Response, base?: BoardDto): Promise<BoardDto> {
  const data: Snapshot = await response.json();
  return 'board_fields' in data ? readFields(response, data.board_fields, base) : rememberFull(response, data).board;
}

export async function readProjectSnapshot(response: Response, base?: ProjectDto): Promise<ProjectDto> {
  const data: Snapshot = await response.json();
  if (!('board_fields' in data)) return rememberFull(response, data);
  if (!base) throw new Error('PCB snapshot expired');
  return { ...base, board: readFields(response, data.board_fields, base.board) };
}
