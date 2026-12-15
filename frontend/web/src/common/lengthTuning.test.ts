import { afterEach, describe, expect, it, vi } from 'vitest';
import { commitLengthTune, previewFromDto, type LengthTuneDto } from './lengthTuning';

const preview: LengthTuneDto = {
  source_trace_id: 'stored-run', net: 'SIG', layer: 'front_copper', width: 2,
  run: { x0: 0, y0: 0, x1: 120, y1: 0 }, points: [[0, 0], [120, 0]],
  teeth: 1, amplitude: 20, full_len: 160, run_len: 120, net_len: 160, delta: 40, horizontal: true,
};

afterEach(() => vi.unstubAllGlobals());

describe('length tuning server commands', () => {
  it('decodes the local preview without an API request', () => {
    const fetchMock = vi.fn(); vi.stubGlobal('fetch', fetchMock);
    expect(previewFromDto(preview).run.id).toBe('stored-run');
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it('commits only a trace id and pointer intent, then adopts the returned board', async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({ ...preview, board: { traces: [] } }), { status: 200 }));
    vi.stubGlobal('fetch', fetchMock);

    const result = await commitLengthTune('p1', { traceId: 'stored-run', x: 50, y: 30, target: 300, tolerance: 5 });

    expect(result.board).toEqual({ traces: [] });
    expect(JSON.parse(fetchMock.mock.calls[0][1].body)).toEqual({
      trace_id: 'stored-run', x: 50, y: 30, target: 300, tolerance: 5,
    });
  });

  it('passes centreline dimensions in mm and radius in percent to the native commit', async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({ ...preview, board: { traces: [] } })));
    vi.stubGlobal('fetch', fetchMock);
    const meander = { min_amplitude_mm: 0.1, max_amplitude_mm: 1, spacing_mm: 0.6, radius_percent: 75 };
    await commitLengthTune('p1', { traceId: 'stored-run', x: 50, y: 30, target: 300, tolerance: 5, meander });
    expect(JSON.parse(fetchMock.mock.calls[0][1].body).meander).toEqual(meander);
  });
});
