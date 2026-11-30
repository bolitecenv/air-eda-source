import { useEffect, useRef, useState } from 'react';
import { apiError } from '../common/projectTransfer';
import { resultAdapter, type ResultSummary } from './analysisResults';
const statusNames: Record<string, string> = { queued: '待機中', running: '計算中', succeeded: '計算完了', failed: '失敗', cancelled: '中止' };
const date = (job: ResultSummary) => new Date(job.created * 1000).toLocaleString();
const number = (value: number | undefined, unit: string) => Number.isFinite(value) ? `${Number(value!.toPrecision(4))} ${unit}` : '—';

/** The list is light; fetch a field only when its row is selected. Never download
 * all historical meshes just to render the result picker. */
export function PcbAnalysisResults({ projectId, open, onClose, onNew, selectedId, busy, selectionError, onSelect }: {
  projectId: string; open: boolean; onClose: () => void; onNew: () => void; selectedId?: string; busy: boolean; selectionError: string; onSelect: (job: ResultSummary) => Promise<boolean>;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [jobs, setJobs] = useState<ResultSummary[]>([]);
  const [selected, setSelected] = useState('');
  const [preview, setPreview] = useState<ResultSummary | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    if (open && !dialog.current?.open) dialog.current?.showModal();
    if (!open && dialog.current?.open) {
      dialog.current.close();
      document.querySelector<HTMLButtonElement>('[aria-label="解析ツールバー"] button[title="解析結果"]')?.focus();
    }
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const abort = new AbortController();
    setJobs([]); setPreview(null); setSelected(''); setError(''); setLoading(true);
    void fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/analysis/jobs`, { signal: abort.signal })
      .then(async response => { if (!response.ok) throw await apiError(response); return response.json() as Promise<{jobs: ResultSummary[]}>; })
      .then(list => {
        if (abort.signal.aborted) return;
        const rows = list.jobs;
        setJobs(rows);
        setSelected(rows.some(j => j.id === selectedId) ? selectedId! : rows.find(j => j.status === 'succeeded')?.id ?? rows[0]?.id ?? '');
      }).catch(e => { if (!abort.signal.aborted) setError(String(e.message ?? e)); })
      .finally(() => { if (!abort.signal.aborted) setLoading(false); });
    return () => abort.abort();
  }, [open, projectId]);
  useEffect(() => {
    if (!open || !selected) return;
    const abort = new AbortController();
    setPreview(null); setError(''); setLoading(true);
    void fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/analysis/jobs/${encodeURIComponent(selected)}`, { signal: abort.signal })
      .then(async response => { if (!response.ok) throw await apiError(response); return response.json() as Promise<ResultSummary>; })
      .then(job => { if (!abort.signal.aborted) setPreview(job); })
      .catch(e => { if (!abort.signal.aborted) setError(String(e.message ?? e)); })
      .finally(() => { if (!abort.signal.aborted) setLoading(false); });
    return () => abort.abort();
  }, [open, selected, projectId]);
  const result = preview?.result;
  const usable = preview?.status === 'succeeded' && !!result && !preview.stale && !!resultAdapter(preview.extension);
  return <dialog ref={dialog} className="pcb-analysis-panel pcb-analysis-results project-light" aria-label="解析結果"
    onCancel={e => { e.preventDefault(); onClose(); }} onClose={onClose} onKeyDown={e => e.stopPropagation()}>
    <header><div><h3>解析結果</h3></div><button autoFocus aria-label="解析結果を閉じる" onClick={onClose}>×</button></header>
    <div className="pcb-analysis-result-browser">
      <div className="pcb-analysis-result-list" role="group" aria-label="保存した解析">
        {jobs.map(job => <button key={job.id} title={job.id} aria-pressed={selected === job.id} onClick={() => setSelected(job.id)}>
          <strong>{resultAdapter(job.extension)?.name ?? job.extension}</strong><span>{date(job)}</span><small>{statusNames[job.status] ?? job.status}</small>
        </button>)}
        {!jobs.length && !loading && !error && <p>保存済みの結果はありません。</p>}
      </div>
      <section className="pcb-analysis-result-detail" aria-label="選択した解析結果" aria-busy={loading}>
        {loading && <p role="status">結果を読み込んでいます…</p>}
        {error && <p role="alert">{error}</p>}
        {!loading && preview && <>
          <h4>{date(preview)}</h4>
          <p className={result && result.status !== 'estimated' ? 'pcb-analysis-warning' : undefined}>{result ? result.status === 'estimated' ? '推定結果' : '未検証の参考結果' : statusNames[preview.status] ?? preview.status}</p>
          {result?.model === 'bare-pcb-two-port-fdtd-v1' ? <dl><dt>2ポート周波数</dt><dd>{preview.parameters?.frequencies_mhz?.join(', ')} MHz</dd></dl> : preview.extension === 'emc-radiation-openems' ? <dl><dt>周波数</dt><dd>{preview.parameters?.frequencies_mhz?.join(', ')} MHz</dd><dt>観測距離</dt><dd>{number(result?.distance_m, 'm')}</dd><dt>最大電界</dt><dd>{number(result?.samples?.length ? Math.max(...result.samples.map(s => s.peak_e_dbuv_m)) : undefined, 'dBµV/m')}</dd></dl> : preview.extension === 'dc-current-voltage' ? null : preview.extension === 'dc-loss' ? <dl><dt>総DC損失</dt><dd>{number(result?.dc_reports?.reduce((sum, r) => sum + r.result.copper_loss_w, 0), 'W')}</dd></dl> : <dl><dt>周囲温度</dt><dd>{number(preview.parameters?.ambient_c, '°C')}</dd><dt>最高基板温度</dt><dd>{number(result?.max_temperature_c, '°C')}</dd><dt>基板への総発熱</dt><dd>{number(result?.generated_w, 'W')}</dd></dl>}
          {preview.stale && <p className="pcb-analysis-warning">現在の基板と設計が異なります。再解析してください。</p>}

          {preview.error && <p role="alert">{preview.error}</p>}
          {(result?.warnings ?? []).map((warning, i) => <p className="pcb-analysis-warning" key={i}>{warning}</p>)}
          <p>{preview.parameters?.output_xy_mm ? 'S21・S11 と基板内の垂直電界を表示します。' : resultAdapter(preview.extension)?.note ?? 'この拡張機能の表示アダプターは登録されていません。'}</p>
        </>}
      </section>
    </div>
    <footer className="pcb-analysis-modal-actions">
      {selectionError && <p role="alert">{selectionError}</p>}
      <button onClick={onNew}>新しい解析</button><button className="pcb-analysis-run" disabled={!usable || loading || busy} onClick={async () => { if (preview && await onSelect(preview)) onClose(); }}>{busy ? '読み込み中…' : '基板に表示'}</button>
    </footer>
  </dialog>;
}
