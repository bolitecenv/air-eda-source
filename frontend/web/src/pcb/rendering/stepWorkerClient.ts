import type { OcctResult } from './stepWorker';
export type { OcctMesh, OcctResult } from './stepWorker';
let worker: Worker | null = null;
let sequence = 0;
const pending = new Map<number, { resolve: (value: OcctResult) => void; reject: (error: Error) => void }>();
export function tessellateStep(bytes: ArrayBuffer): Promise<OcctResult> {
  if (!worker) {
    worker = new Worker(new URL('./stepWorker.ts', import.meta.url), { type: 'module' });
    worker.onmessage = (event: MessageEvent<{ id: number; result: OcctResult; error?: string }>) => {
      const request = pending.get(event.data.id);
      pending.delete(event.data.id);
      if (event.data.error) request?.reject(new Error(event.data.error));
      else request?.resolve(event.data.result);
    };
    worker.onerror = () => {
      for (const request of pending.values()) request.reject(new Error('3Dモデル変換に失敗しました。'));
      pending.clear(); worker?.terminate(); worker = null;
    };
  }
  const id = ++sequence;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    worker!.postMessage({ id, bytes }, [bytes]);
  });
}
