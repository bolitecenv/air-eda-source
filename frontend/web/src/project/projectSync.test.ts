import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { STREAM_OPEN_TIMEOUT_MS, subscribeToProjectUpdates } from './projectSync';
import { readProjectSnapshot } from './boardSnapshot';
import type { ProjectDto } from './projectModel';
import { isSelfRevision } from '../common/revisionSync';

vi.mock('../common/revisionSync', () => ({ isSelfRevision: vi.fn(() => false) }));

class FakeEventSource {
  static latest: FakeEventSource;
  handlers = new Map<string, (event: { data: string }) => void>();
  onerror: (() => void) | null = null;
  onopen: (() => void) | null = null;
  close = vi.fn();

  constructor(public url: string) { FakeEventSource.latest = this; }
  addEventListener(kind: string, handler: (event: { data: string }) => void) {
    this.handlers.set(kind, handler);
  }
  emit(kind: string, payload: unknown) {
    this.handlers.get(kind)?.({ data: JSON.stringify(payload) });
  }
}

const project = { id: 'sync-project' } as ProjectDto;
const fetchMock = vi.fn<typeof fetch>();
let dispose: (() => void) | undefined;

function subscribe() {
  const onProject = vi.fn();
  dispose = subscribeToProjectUpdates(project.id, onProject);
  return { stream: FakeEventSource.latest, onProject };
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal('window', globalThis);
  vi.stubGlobal('EventSource', FakeEventSource);
  vi.stubGlobal('fetch', fetchMock);
  fetchMock.mockReset();
  vi.mocked(isSelfRevision).mockReset().mockReturnValue(false);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe('project update subscription', () => {
  it('baselines the stream and coalesces a burst without reloading its own edits', async () => {
    const { stream, onProject } = subscribe();
    expect(stream.url).toBe('/api/v1/projects/sync-project/events');
    stream.emit('revision', { revision: 1 });
    await vi.advanceTimersByTimeAsync(300);
    expect(fetchMock).not.toHaveBeenCalled();

    fetchMock.mockResolvedValue(Response.json(project));
    stream.emit('revision', { revision: 2 });
    stream.emit('revision', { revision: 3 });
    await vi.advanceTimersByTimeAsync(249);
    expect(fetchMock).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(onProject).toHaveBeenCalledWith(project);

    stream.emit('revision', { revision: 3 });
    stream.emit('revision', { revision: 4 });
    // The write response may arrive after its event, during the echo grace.
    vi.mocked(isSelfRevision).mockImplementation((revision) => revision === 4);
    await vi.advanceTimersByTimeAsync(300);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it('merges a burst once and refetches if a manual load replaced its base', async () => {
    const tag = 'base.parts.traces.vias.zones.settings.texts';
    const initial = await readProjectSnapshot(Response.json({ ...project, board: { texts: [], vias: [] } },
      { headers: { 'x-air-pcb-context': tag } }));
    let current = initial;
    const onProject = vi.fn((next: ProjectDto) => { current = next; });
    dispose = subscribeToProjectUpdates(project.id, onProject, () => current);
    const stream = FakeEventSource.latest;
    stream.emit('revision', { revision: 2, pcb: { tag: tag + '2', fields: { texts: [{ id: 'a' }] } } });
    stream.emit('revision', { revision: 3, pcb: { tag: tag.replace('vias', 'vias3') + '2', fields: { vias: [{ id: 'b' }] } } });
    await vi.advanceTimersByTimeAsync(70);
    expect(onProject).toHaveBeenCalledOnce();
    expect(current.board).toMatchObject({ texts: [{ id: 'a' }], vias: [{ id: 'b' }] });
    expect(fetchMock).not.toHaveBeenCalled();

    stream.emit('revision', { revision: 4, pcb: { tag: tag.replace('vias', 'vias3') + '4', fields: { texts: [] } } });
    current = initial;
    fetchMock.mockResolvedValueOnce(Response.json(initial));
    await vi.advanceTimersByTimeAsync(70);
    expect(fetchMock).toHaveBeenCalledOnce();
    expect(onProject).toHaveBeenCalledTimes(2);
    expect(current).toEqual(initial);
  });

  it('polls while disconnected and stops polling when the stream recovers', async () => {
    const { stream, onProject } = subscribe();
    stream.emit('revision', { revision: 1 });
    fetchMock.mockResolvedValueOnce(Response.json({ revision: 2 })).mockResolvedValueOnce(Response.json(project));
    stream.onerror?.();
    stream.onerror?.();
    await vi.advanceTimersByTimeAsync(3250);
    expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([
      '/api/v1/projects/sync-project/revision', '/api/v1/projects/sync-project',
    ]);
    expect(onProject).toHaveBeenCalledOnce();
    stream.onopen?.();
    await vi.advanceTimersByTimeAsync(6000);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it('checks activity revisions without resetting the editor for metadata-only progress', async () => {
    const { stream, onProject } = subscribe();
    stream.emit('revision', { revision: 7 });
    fetchMock.mockResolvedValue(Response.json({ revision: 7 }));
    stream.emit('activity', {});
    stream.emit('activity', {});
    await vi.advanceTimersByTimeAsync(500);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(onProject).not.toHaveBeenCalled();
  });

  it('closes the stream and cancels all pending timers when leaving the project', async () => {
    const { stream, onProject } = subscribe();
    stream.emit('revision', { revision: 1 });
    stream.emit('revision', { revision: 2 });
    stream.emit('activity', {});
    stream.onerror?.();
    dispose?.();
    dispose = undefined;
    await vi.advanceTimersByTimeAsync(6000);
    expect(stream.close).toHaveBeenCalledOnce();
    expect(fetchMock).not.toHaveBeenCalled();
    expect(onProject).not.toHaveBeenCalled();
  });

  it('ignores a stale project response after a newer revision has loaded', async () => {
    const { stream, onProject } = subscribe();
    let finishOld!: (response: Response) => void;
    fetchMock.mockImplementationOnce(() => new Promise((resolve) => { finishOld = resolve; }))
      .mockResolvedValueOnce(Response.json({ ...project, name: 'new' }));
    stream.emit('revision', { revision: 1 });
    stream.emit('revision', { revision: 2 });
    await vi.advanceTimersByTimeAsync(250);
    stream.emit('revision', { revision: 3 });
    await vi.advanceTimersByTimeAsync(250);
    finishOld(Response.json({ ...project, name: 'old' }));
    await vi.advanceTimersByTimeAsync(0);
    expect(onProject.mock.calls).toEqual([[{ ...project, name: 'new' }]]);
  });

  it('does not deliver a project response that finishes after disposal', async () => {
    const { stream, onProject } = subscribe();
    let finish!: (response: Response) => void;
    fetchMock.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    stream.emit('revision', { revision: 1 });
    stream.emit('revision', { revision: 2 });
    await vi.advanceTimersByTimeAsync(250);
    dispose?.();
    dispose = undefined;
    finish(Response.json(project));
    await vi.advanceTimersByTimeAsync(0);
    expect(onProject).not.toHaveBeenCalled();
  });
});

describe('a stream that never opens', () => {
  it('is closed after a few seconds and the revision is polled instead', async () => {
    const { stream, onProject } = subscribe();
    fetchMock.mockImplementation(async (input) =>
      String(input).endsWith('/revision') ? Response.json({ revision: 1 }) : Response.json(project),
    );
    await vi.advanceTimersByTimeAsync(STREAM_OPEN_TIMEOUT_MS - 100);
    expect(stream.close).not.toHaveBeenCalled();
    expect(fetchMock).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(100);
    expect(stream.close).toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(3000);
    expect(fetchMock).toHaveBeenLastCalledWith('/api/v1/projects/sync-project/revision');
    // The first polled revision baselines; a later one pulls the project.
    fetchMock.mockImplementation(async (input) =>
      String(input).endsWith('/revision') ? Response.json({ revision: 2 }) : Response.json(project),
    );
    await vi.advanceTimersByTimeAsync(3000 + 300);
    expect(onProject).toHaveBeenCalledWith(project);
  });

  it('is kept when it opens in time', async () => {
    const { stream } = subscribe();
    stream.onopen?.();
    await vi.advanceTimersByTimeAsync(STREAM_OPEN_TIMEOUT_MS * 3);
    expect(stream.close).not.toHaveBeenCalled();
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
