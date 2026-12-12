import { apiError } from '../../common/projectTransfer';
import { computeError } from './computeError';
import type { RoutingSegment } from '../../common/routing';
import type { ViaClearanceViolation } from './routePreviewWasm';

export type PreviewInput = {
  contextKey: string;
  url: string;
  body: string;
  point?: { x: number; y: number };
  checkVia?: boolean;
  viaFallback?: { x: number; y: number };
};
type WorkerReply<T> = {
  id: number;
  segments: T | null;
  viaViolation?: ViaClearanceViolation | null;
  error?: string;
};
const SNAPSHOT_TTL_MS = 15_000;

/** One prepared leg per editor; only cursor coordinates change during a gesture. */
export class LocalRoutePreview<T = RoutingSegment[]> {
  private worker: Worker | null = null;
  private failure: Error | null = null;
  private context: { key: string; loadedAt: number } | null = null;
  private sequence = 0;
  private epoch = 0;
  private abort: AbortController | null = null;
  private viaViolationValue: ViaClearanceViolation | null = null;
  private pending: { id: number; resolve: (segments: T | null) => void; reject: (error: Error) => void; timer: ReturnType<typeof setTimeout> } | null = null;

  constructor(
    private readonly createWorker = () => new Worker(new URL('./routePreview.worker.ts', import.meta.url), { type: 'module' }),
    private readonly fetchContext: typeof fetch = (...args) => fetch(...args),
  ) {}

  invalidate() {
    this.epoch++;
    this.context = null;
    this.failure = null;
    this.viaViolationValue = null;
    this.abort?.abort();
    this.abort = null;
    // A synchronous WASM search cannot receive a cancel message while running.
    // Terminate obsolete work on a changed leg/board; the next request gets a
    // fresh Worker, without disabling local routing for the rest of the editor.
    if (this.pending) {
      this.worker?.terminate();
      this.worker = null;
      this.finish(null);
    }
  }
  dispose() {
    this.invalidate();
    this.worker?.terminate();
    this.worker = null;
    this.finish(null);
  }
  private finish(segments: T | null) {
    if (!this.pending) return;
    clearTimeout(this.pending.timer);
    const { resolve } = this.pending;
    this.pending = null;
    resolve(segments);
  }
  private fail(error = computeError()) {
    this.failure = error;
    this.context = null;
    this.worker?.terminate();
    this.worker = null;
    if (this.pending) {
      clearTimeout(this.pending.timer);
      const { reject } = this.pending;
      this.pending = null;
      reject(error);
    }
  }
  get lastViaViolation(): ViaClearanceViolation | null {
    return this.viaViolationValue;
  }

  async preview(request: PreviewInput): Promise<T | null> {
    if (this.failure) throw this.failure;
    const epoch = this.epoch;
    this.viaViolationValue = null;
    try {
      if (!this.worker) {
        this.worker = this.createWorker();
        this.worker.onmessage = (event: MessageEvent<WorkerReply<T>>) => {
          if (event.data.id !== this.pending?.id) return;
          this.viaViolationValue = event.data.viaViolation ?? null;
          if (event.data.error || event.data.segments === null) this.fail(computeError(event.data.error?.includes('mismatch') ? 'version' : 'unavailable'));
          else this.finish(event.data.segments);
        };
        this.worker.onerror = () => this.fail();
        this.worker.onmessageerror = () => this.fail();
      }
      let snapshot: string | undefined;
      if (this.context?.key !== request.contextKey || Date.now() - this.context.loadedAt >= SNAPSHOT_TTL_MS) {
        const abort = new AbortController();
        this.abort = abort;
        const timeout = setTimeout(() => abort.abort(), 2_000);
        try {
          const response = await this.fetchContext(`${request.url}/context`, {
            method: 'POST', headers: { 'Content-Type': 'application/json' }, body: request.body,
            signal: abort.signal, cache: 'no-store',
          });
          if (!response.ok) {
            if (response.status === 401 || response.status === 403) { const error = await apiError(response); this.fail(error); throw error; }
            throw computeError('context');
          }
          snapshot = await response.text();
        } finally {
          clearTimeout(timeout);
          if (this.abort === abort) this.abort = null;
        }
      }
      if (epoch !== this.epoch || !this.worker) return null;
      const body = JSON.parse(request.body) as { x2: number; y2: number };
      const { x, y } = request.point ?? { x: body.x2, y: body.y2 };
      const id = ++this.sequence;
      const segments = await new Promise<T | null>((resolve, reject) => {
        const timer = setTimeout(() => this.fail(computeError('timeout')), 3_000);
        this.pending = { id, resolve, reject, timer };
        this.worker!.postMessage({
          id,
          snapshot,
          x,
          y,
          ...(request.checkVia ? { checkVia: true, viaFallback: request.viaFallback } : {}),
        });
      });
      if (epoch !== this.epoch) return null;
      if (!this.failure) this.context = { key: request.contextKey, loadedAt: snapshot === undefined ? this.context!.loadedAt : Date.now() };
      return segments;
    } catch (error) {
      if (epoch !== this.epoch) return null;
      const failure = this.failure ?? (error instanceof Error && error.message.includes("再試行") ? error : computeError());
      this.fail(failure);
      throw failure;
    }
  }
}

/** Require successful browser computation before explicit server validation.
 * A separate short-lived Worker avoids racing the pointer preview queue. */
export async function requireLocalPreview<T>(request: PreviewInput): Promise<T> {
  const client = new LocalRoutePreview<T>();
  try {
    const result = await client.preview(request);
    if (result === null) throw computeError();
    return result;
  } finally { client.dispose(); }
}

export async function requireLocalPreviewWithVia<T>(
  request: PreviewInput,
): Promise<{ result: T; viaViolation: ViaClearanceViolation | null }> {
  const client = new LocalRoutePreview<T>();
  try {
    const result = await client.preview(request);
    if (result === null) throw computeError();
    return { result, viaViolation: client.lastViaViolation };
  } finally { client.dispose(); }
}
