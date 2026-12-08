import { useText } from '../common/language';
import { useEffect, useRef, useState } from 'react';
import { apiError } from '../common/projectTransfer';
import { localizedResultAdapter, resultAdapter, type ResultSummary } from './analysisResults';
const number = (value: number | undefined, unit: string) => Number.isFinite(value) ? `${Number(value!.toPrecision(4))} ${unit}` : '—';

/** The list is light; fetch a field only when its row is selected. Never download
 * all historical meshes just to render the result picker. */
export function PcbAnalysisResults({ projectId, open, onClose, onNew, selectedId, busy, selectionError, onSelect }: {
  projectId: string; open: boolean; onClose: () => void; onNew: () => void; selectedId?: string; busy: boolean; selectionError: string; onSelect: (job: ResultSummary) => Promise<boolean>;
}) {
  const uiText = useText();
  const statusNames: Record<string, string> = { queued: uiText('待機中', 'Queued'), running: uiText('計算中', 'Running'), succeeded: uiText('計算完了', 'Completed'), failed: uiText('失敗', 'Failed'), cancelled: uiText('中止', 'Cancelled') };
  const date = (job: ResultSummary) => new Date(job.created * 1000).toLocaleString(uiText('ja-JP', 'en-US'));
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
      document.getElementById('pcb-analysis-results-button')?.focus();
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
  return <dialog ref={dialog} className="pcb-analysis-panel pcb-analysis-results project-light" aria-label={uiText('解析結果', 'Analysis results')}
    onCancel={e => { e.preventDefault(); onClose(); }} onClose={onClose} onKeyDown={e => e.stopPropagation()}>
    <header><div><h3>{uiText('解析結果', 'Analysis results')}</h3></div><button autoFocus aria-label={uiText('解析結果を閉じる', 'Close analysis results')} onClick={onClose}>×</button></header>
    <div className="pcb-analysis-result-browser">
      <div className="pcb-analysis-result-list" role="group" aria-label={uiText('保存した解析', 'Saved analyses')}>
        {jobs.map(job => <button key={job.id} title={job.id} aria-pressed={selected === job.id} onClick={() => setSelected(job.id)}>
          <strong>{localizedResultAdapter(job.extension, uiText)?.name ?? job.extension}</strong><span>{date(job)}</span><small>{statusNames[job.status] ?? job.status}</small>
        </button>)}
        {!jobs.length && !loading && !error && <p>{uiText('保存済みの結果はありません。', 'No saved results yet.')}</p>}
      </div>
      <section className="pcb-analysis-result-detail" aria-label={uiText('選択した解析結果', 'Selected analysis result')} aria-busy={loading}>
        {loading && <p role="status">{uiText('結果を読み込んでいます…', 'Loading result…')}</p>}
        {error && <p role="alert">{error}</p>}
        {!loading && preview && <>
          <h4>{date(preview)}</h4>
          <p className={result && result.status !== 'estimated' ? 'pcb-analysis-warning' : undefined}>{result ? result.status === 'estimated' ? uiText('推定結果', 'Estimated result') : uiText('未検証の参考結果', 'Unverified reference result') : statusNames[preview.status] ?? preview.status}</p>
          {result?.model === 'bare-pcb-two-port-fdtd-v1' ? <dl><dt>{uiText('2ポート周波数', 'Two-port frequencies')}</dt><dd>{preview.parameters?.frequencies_mhz?.join(', ')} MHz</dd></dl> : preview.extension === 'emc-radiation-openems' ? <dl><dt>{uiText('周波数', 'Frequency')}</dt><dd>{preview.parameters?.frequencies_mhz?.join(', ')} MHz</dd><dt>{uiText('観測距離', 'Observation distance')}</dt><dd>{number(result?.distance_m, 'm')}</dd><dt>{uiText('最大電界', 'Peak electric field')}</dt><dd>{number(result?.samples?.length ? Math.max(...result.samples.map(s => s.peak_e_dbuv_m)) : undefined, 'dBµV/m')}</dd></dl> : preview.extension === 'dc-current-voltage' ? null : preview.extension === 'dc-loss' ? <dl><dt>{uiText('総DC損失', 'Total DC loss')}</dt><dd>{number(result?.dc_reports?.reduce((sum, r) => sum + r.result.copper_loss_w, 0), 'W')}</dd></dl> : <dl><dt>{uiText('周囲温度', 'Ambient temperature')}</dt><dd>{number(preview.parameters?.ambient_c, '°C')}</dd><dt>{uiText('最高基板温度', 'Peak board temperature')}</dt><dd>{number(result?.max_temperature_c, '°C')}</dd><dt>{uiText('基板への総発熱', 'Total heat transferred to board')}</dt><dd>{number(result?.generated_w, 'W')}</dd></dl>}
          {preview.stale && <p className="pcb-analysis-warning">{uiText('現在の基板と設計が異なります。再解析してください。', 'The design differs from the current board. Run the analysis again.')}</p>}

          {preview.error && <p role="alert">{preview.error}</p>}
          {(result?.warnings ?? []).map((warning, i) => <p className="pcb-analysis-warning" key={i}>{warning}</p>)}
          <p>{preview.parameters?.output_xy_mm ? uiText('S21・S11 と基板内の垂直電界を表示します。', 'Displays S21, S11 and the vertical electric field inside the board.') : localizedResultAdapter(preview.extension, uiText)?.note ?? uiText('この拡張機能の表示アダプターは登録されていません。', 'No display adapter is registered for this extension.')}</p>
        </>}
      </section>
    </div>
    <footer className="pcb-analysis-modal-actions">
      {selectionError && <p role="alert">{selectionError}</p>}
      <button onClick={onNew}>{uiText('新しい解析', 'New analysis')}</button><button className="pcb-analysis-run" disabled={!usable || loading || busy} onClick={async () => { if (preview && await onSelect(preview)) onClose(); }}>{busy ? uiText('読み込み中…', 'Loading…') : uiText('基板に表示', 'Show on board')}</button>
    </footer>
  </dialog>;
}
