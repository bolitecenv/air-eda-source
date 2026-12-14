import { useEffect, useMemo, useState } from 'react';
import { findUnconnectedCopper, type CopperSelection } from './connectedCopper';

type Input = Parameters<typeof findUnconnectedCopper>;
const empty: CopperSelection = { traceIds: [], viaIds: [] };

// Cleanup can delete copper. Never offer results from a previous board revision,
// even during the render before the old worker's effect gets cleaned up.
export function useUnconnectedCopper(...[traces, vias, pads, zones, placed]: Input): CopperSelection {
  const input = useMemo<Input>(() => [traces, vias, pads, zones, placed], [traces, vias, pads, zones, placed]);
  const [result, setResult] = useState<{ input: Input; selection: CopperSelection }>();
  const asyncScan = traces.length + vias.length > 1000 && typeof Worker !== 'undefined';
  const immediate = useMemo(() => asyncScan ? empty : findUnconnectedCopper(...input), [asyncScan, input]);
  useEffect(() => {
    if (!asyncScan || (placed && !pads.length)) return;
    let worker: Worker | undefined;
    const timer = setTimeout(() => {
      const fallback = () => {
        worker?.terminate();
        setResult({ input, selection: findUnconnectedCopper(...input) });
      };
      try {
        worker = new Worker(new URL('./unconnected.worker.ts', import.meta.url), { type: 'module' });
        worker.onmessage = (event: MessageEvent<CopperSelection>) => {
          worker?.terminate();
          setResult({ input, selection: event.data });
        };
        worker.onerror = fallback;
        worker.postMessage(input);
      } catch {
        fallback();
      }
    }, 120);
    return () => { clearTimeout(timer); worker?.terminate(); };
  }, [asyncScan, input, placed, pads]);
  return asyncScan && result?.input === input ? result.selection : immediate;
}
