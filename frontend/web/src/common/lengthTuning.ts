// Interactive length tuning is a server command. The browser sends only a
// pointer and user intent; the server resolves the stored trace, computes the
// net length, and owns the committed replacement geometry and IDs.

export type TuneRun = {
  id: string;
  netName: string;
  layer: string;
  width: number;
  horizontal: boolean;
  x0: number;
  y0: number;
  x1: number;
  y1: number;
};

export type SerpentineGeometry = {
  pts: Array<[number, number]>;
  teeth: number;
  amplitude: number;
  fullLen: number;
  runLen: number;
  netLen: number;
  delta: number;
  horizontal: boolean;
};

export type TuneHud = { current: number; target: number; delta: number };

export type LengthTunePreview = { run: TuneRun; geometry: SerpentineGeometry };

export type LengthTuneDto = {
  source_trace_id: string;
  net: string;
  layer: string;
  width: number;
  run: { x0: number; y0: number; x1: number; y1: number };
  points: Array<[number, number]>;
  teeth: number;
  amplitude: number;
  full_len: number;
  run_len: number;
  net_len: number;
  delta: number;
  horizontal: boolean;
};

export function previewFromDto(dto: LengthTuneDto): LengthTunePreview {
  return {
    run: {
      id: dto.source_trace_id,
      netName: dto.net,
      layer: dto.layer,
      width: dto.width,
      horizontal: dto.horizontal,
      ...dto.run,
    },
    geometry: {
      pts: dto.points,
      teeth: dto.teeth,
      amplitude: dto.amplitude,
      fullLen: dto.full_len,
      runLen: dto.run_len,
      netLen: dto.net_len,
      delta: dto.delta,
      horizontal: dto.horizontal,
    },
  };
}

async function commandError(response: Response, command: string): Promise<Error> {
  const body = await response.text();
  try {
    const parsed = JSON.parse(body) as { error?: string };
    if (parsed.error) return new Error(parsed.error);
  } catch {
    // Retain the HTTP response below when an intermediary returns non-JSON.
  }
  return new Error(`${command} ${response.status}${body ? ` ${body}` : ''}`);
}

export type MeanderSettings = {
  start?: [number, number];
  min_amplitude_mm: number;
  max_amplitude_mm: number;
  spacing_mm: number;
  radius_percent: number;
};

export type LengthTuneRequest = {
  meander?: MeanderSettings;
  x: number; y: number; target: number; tolerance: number;
  traceId?: string; visibleLayers?: string[];
};

export async function commitLengthTune(
  projectId: string,
  request: LengthTuneRequest & { traceId: string },
): Promise<LengthTunePreview & { board: unknown }> {
  const response = await fetch(`/api/v1/projects/${projectId}/autoroute/length-tune/commit`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      trace_id: request.traceId,
      meander: request.meander,
      x: request.x,
      y: request.y,
      target: request.target,
      tolerance: request.tolerance,
    }),
  });
  if (!response.ok) throw await commandError(response, 'length-tune commit');
  const dto = (await response.json()) as LengthTuneDto & { board: unknown };
  return { ...previewFromDto(dto), board: dto.board };
}
