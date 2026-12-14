import { computeError } from './computeError';
import type { BoardDto } from '../boardSync';
import type { AutoRouteProgress } from '../types';
export type ComputeKind = 'autoroute' | 'auto_place' | 'match_lengths' | 'match_diff_pairs' | 'length_preview' | 'move_repair' | 'placement_route' | 'bus_via';
export type ComputeRequest = { kind: ComputeKind; options: unknown };
export type ComputeOutput<T = unknown> = { operations: unknown[]; result: T };
type Context = { context_id: string; snapshot: { engine_build: string } };
export type ComputationPreview = { candidate_id: string; safe_to_apply: boolean; regression_issue_count: number; diff_pair_metrics?: Array<{ new_signal_issues?: unknown[] }> };
const aborted = () => new DOMException('計算を中止しました', 'AbortError');
async function json<T>(response: Response): Promise<T> {
  const body = await response.json();
  if (!response.ok) {
    if (String(body.error).includes('engine changed')) throw computeError('version');
    throw new Error(body.error ?? `${response.status}`);
  }
  return body as T;
}
/** One editor-owned Worker. Cancellation terminates synchronous WASM and never applies a late reply. */
export class LocalBoardCompute {
  private worker: Worker | null = null;
  private loaded = false;
  private abort = new AbortController();
  private sequence = 0;
  private snapshot: { project: string; context: Context; encoded: string; time: number } | null = null;
  private pending: { id: number; resolve(value: ComputeOutput): void; reject(error: Error): void; timer: ReturnType<typeof setTimeout>; ceilingTimer: ReturnType<typeof setTimeout>; progress?: (p: AutoRouteProgress) => void } | null = null;
  constructor(private readonly createWorker = () => new Worker(new URL('./boardCompute.worker.ts', import.meta.url), { type: 'module' }), private readonly fetcher: typeof fetch = (...args) => fetch(...args)) {}
  cancel() {
    this.abort.abort(); this.abort = new AbortController();
    this.worker?.terminate(); this.worker = null; this.loaded = false; this.snapshot = null;
    if (this.pending) { clearTimeout(this.pending.timer); clearTimeout(this.pending.ceilingTimer); this.pending.reject(aborted()); this.pending = null; }
  }
  dispose() { this.cancel(); }
  private async context(project: string, request: ComputeRequest, signal: AbortSignal, reuse: boolean) {
    if (reuse && this.snapshot?.project === project && Date.now() - this.snapshot.time < 15_000) return this.snapshot;
    const context = await json<Context>(await this.fetcher(`/api/v1/projects/${encodeURIComponent(project)}/board/compute/context`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(request), cache: 'no-store', signal,
    }));
    if (signal.aborted) throw aborted();
    this.loaded = false;
    return this.snapshot = { project, context, encoded: JSON.stringify(context.snapshot), time: Date.now() };
  }
  private runWorker(request: ComputeRequest, snapshot: string, timeout: number, progress?: (p: AutoRouteProgress) => void): Promise<ComputeOutput> {
    try {
      if (!this.worker) {
        this.worker = this.createWorker();
        this.worker.onmessage = event => {
          const p = this.pending; if (!p || event.data.id !== p.id) return;
          if (event.data.progress) {
            clearTimeout(p.timer);
            p.timer = setTimeout(() => this.failWorker('timeout'), timeout);
            p.progress?.(event.data.progress);
            return;
          }
          clearTimeout(p.timer); clearTimeout(p.ceilingTimer); this.pending = null;
          if (event.data.unavailable) { this.worker?.terminate(); this.worker = null; this.loaded = false; p.reject(computeError(String(event.data.unavailable).includes('mismatch') ? 'version' : 'unavailable')); }
          else if (event.data.error) p.reject(new Error(event.data.error));
          else { this.loaded = true; p.resolve(event.data.output); }
        };
        this.worker.onerror = this.worker.onmessageerror = () => this.failWorker();
      }
      const id = ++this.sequence;
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => this.failWorker('timeout'), timeout);
        const ceilingTimer = setTimeout(() => this.failWorker('timeout'), Math.max(timeout * 3, 300_000));
        this.pending = { id, resolve, reject, timer, ceilingTimer, progress };
        try { this.worker!.postMessage({ id, snapshot: this.loaded ? undefined : snapshot, request }); } catch { this.failWorker(); }
      });
    } catch { this.worker?.terminate(); this.worker = null; this.loaded = false; return Promise.reject(computeError()); }
  }
  private failWorker(reason: 'unavailable' | 'timeout' = 'unavailable') { this.worker?.terminate(); this.worker = null; this.loaded = false;
    if (this.pending) { const p = this.pending; this.pending = null; clearTimeout(p.timer); clearTimeout(p.ceilingTimer); p.reject(computeError(reason)); }
  }
  async preview<T>(project: string, options: unknown): Promise<T> {
    // A newer pointer supersedes a still-running request, including its context fetch.
    if (this.pending) this.cancel(); else { this.abort.abort(); this.abort = new AbortController(); }
    const signal = this.abort.signal;
    try {
      const request: ComputeRequest = { kind: 'length_preview', options };
      let cached;
      try { cached = await this.context(project, request, signal, true); } catch (error) { if (signal.aborted) throw aborted(); throw computeError('context'); }
      const output = await this.runWorker(request, cached.encoded, 3_000);
      if (signal.aborted) throw aborted(); return output.result as T;
    } catch (error) { if (signal.aborted || (error as Error).name === 'AbortError') throw aborted(); throw error; }
  }
  async plan<T>(project: string, request: ComputeRequest, progress?: (p: AutoRouteProgress) => void): Promise<{ output: ComputeOutput<T>; preview: ComputationPreview; project: string; signal: AbortSignal }> {
    this.cancel(); const signal = this.abort.signal;
    let prepared;
    try { prepared = await this.context(project, request, signal, false); }
    catch { if (signal.aborted) throw aborted(); throw computeError('context'); }
    // Fixed-length reconstruction can require multiple complete pour checks.
    const timeout = request.kind === 'match_lengths' ? 600_000 : 120_000;
    let output = await this.runWorker(request, prepared.encoded, timeout, progress);
    if (signal.aborted) throw aborted();
    const validate = async (candidate: ComputeOutput) => json<ComputationPreview>(await this.fetcher(`/api/v1/projects/${encodeURIComponent(project)}/board/compute/validate`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, signal,
      body: JSON.stringify({ context_id: prepared.context.context_id, engine_build: prepared.context.snapshot.engine_build, operations: candidate.operations }),
    }));
    let preview = await validate(output);
    if (signal.aborted) throw aborted();
    if (!preview.safe_to_apply && request.kind === 'bus_via') {
      const alternatives = (output.result as { alternatives?: ComputeOutput[] }).alternatives ?? [];
      for (const alternative of alternatives.slice(0, 1)) {
        preview = await validate(alternative); if (signal.aborted) throw aborted();
        output = alternative; if (preview.safe_to_apply) break;
      }
    }
    return { output: output as ComputeOutput<T>, preview, project, signal };
  }
  async apply<T>(plan: Awaited<ReturnType<LocalBoardCompute['plan']>>): Promise<{ result: T; board: BoardDto }> {
    const { preview, project, signal } = plan;
    if (signal.aborted) throw aborted();
    if (!preview.candidate_id) throw new Error('適用候補を取得できませんでした');
    const applied = await json<{ result: { project: { board: BoardDto } } }>(await this.fetcher(`/api/v1/projects/${encodeURIComponent(project)}/board/candidates/${encodeURIComponent(preview.candidate_id)}/apply`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' }));
    return { result: plan.output.result as T, board: applied.result.project.board };
  }
  async commit<T>(project: string, request: ComputeRequest, progress?: (p: AutoRouteProgress) => void) {
    return this.apply<T>(await this.plan<T>(project, request, progress));
  }
}
