import { describe, expect, it } from 'vitest';
import { applyBoardNotice, readBoardSnapshot, readProjectSnapshot, sameBoardContext } from './boardSnapshot';

const header = 'x-air-pcb-context';
const tag = 'project.parts.traces.vias.zones.settings.texts';
const via = { id: 'via1', x: 10, y: 2, diameter: 6, drill: 2 };
const response = (data: unknown, context: string) => new Response(JSON.stringify(data), { headers: { [header]: context } });
const initial = () => readProjectSnapshot(response({ id: 'test', board: { footprints: [], vias: [via], texts: [] } }, tag));

describe('conditional PCB snapshots', () => {
  it('keeps unchanged geometry by identity and applies deletions to an empty collection', async () => {
    const project = await initial();
    const labelEdit = applyBoardNotice(project, { tag: tag + '2', fields: { texts: [] } })!;
    expect(labelEdit.board.vias).toBe(project.board.vias);
    expect(sameBoardContext(project.board, labelEdit.board)).toBe(true);
    const deleted = await readProjectSnapshot(response({ board_fields: { vias: [] } }, tag.replace('vias','vias2')), project);
    expect(deleted.board.vias).toEqual([]);
    expect(project.board.vias).toEqual([via]);
    expect(sameBoardContext(project.board, deleted.board)).toBe(false);
  });

  it('rejects a gap or a notice for a different project over either transport', async () => {
    const project = await initial();
    for (const other of [tag.replace('traces','new'), tag.replace('project','other')]) {
      expect(applyBoardNotice(project, { tag: other, fields: { texts: [] } })).toBeNull();
      await expect(readBoardSnapshot(response({ board_fields: { texts: [] } }, other), project.board)).rejects.toThrow();
    }
  });
});
