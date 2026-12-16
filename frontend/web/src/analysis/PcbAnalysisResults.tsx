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
  const statusNames: Record<string, string> = { queued: uiText('ui.queued_2'), running: uiText('ui.running_2'), succeeded: uiText('ui.completed_3'), failed: uiText('ui.failed'), cancelled: uiText('ui.cancelled_2') };
  const date = (job: ResultSummary) => new Date(job.created * 1000).toLocaleString(uiText('ui.en_us'));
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
  return <dialog ref={dialog} className="pcb-analysis-panel pcb-analysis-results project-light" aria-label={uiText('ui.analysis_results')}
    onCancel={e => { e.preventDefault(); onClose(); }} onClose={onClose} onKeyDown={e => e.stopPropagation()}>
    <header><div><h3>{uiText('ui.analysis_results')}</h3></div><button autoFocus aria-label={uiText('ui.close_analysis_results')} onClick={onClose}>×</button></header>
    <div className="pcb-analysis-result-browser">
      <div className="pcb-analysis-result-list" role="group" aria-label={uiText('ui.saved_analyses')}>
        {jobs.map(job => <button key={job.id} title={job.id} aria-pressed={selected === job.id} onClick={() => setSelected(job.id)}>
          <strong>{localizedResultAdapter(job.extension, uiText)?.name ?? job.extension}</strong><span>{date(job)}</span><small>{statusNames[job.status] ?? job.status}</small>
        </button>)}
        {!jobs.length && !loading && !error && <p>{uiText('ui.no_saved_results_yet')}</p>}
      </div>
      <section className="pcb-analysis-result-detail" aria-label={uiText('ui.selected_analysis_result')} aria-busy={loading}>
        {loading && <p role="status">{uiText('ui.loading_result')}</p>}
        {error && <p role="alert">{error}</p>}
        {!loading && preview && <>
          <h4>{date(preview)}</h4>
          <p className={result && result.status !== 'estimated' ? 'pcb-analysis-warning' : undefined}>{result ? result.status === 'estimated' ? uiText('ui.estimated_result') : uiText('ui.unverified_reference_result') : statusNames[preview.status] ?? preview.status}</p>
          {result?.model === 'bare-pcb-two-port-fdtd-v1' ? <dl><dt>{uiText('ui.two_port_frequencies')}</dt><dd>{preview.parameters?.frequencies_mhz?.join(', ')} MHz</dd></dl> : preview.extension === 'emc-radiation-openems' ? <dl><dt>{uiText('ui.frequency')}</dt><dd>{preview.parameters?.frequencies_mhz?.join(', ')} MHz</dd><dt>{uiText('ui.observation_distance')}</dt><dd>{number(result?.distance_m, 'm')}</dd><dt>{uiText('ui.peak_electric_field')}</dt><dd>{number(result?.samples?.length ? Math.max(...result.samples.map(s => s.peak_e_dbuv_m)) : undefined, 'dBµV/m')}</dd></dl> : preview.extension === 'dc-current-voltage' ? null : preview.extension === 'dc-loss' ? <dl><dt>{uiText('ui.total_dc_loss')}</dt><dd>{number(result?.dc_reports?.reduce((sum, r) => sum + r.result.copper_loss_w, 0), 'W')}</dd></dl> : <dl><dt>{uiText('ui.ambient_temperature')}</dt><dd>{number(preview.parameters?.ambient_c, '°C')}</dd><dt>{uiText('ui.peak_board_temperature')}</dt><dd>{number(result?.max_temperature_c, '°C')}</dd><dt>{uiText('ui.total_heat_transferred_to_board')}</dt><dd>{number(result?.generated_w, 'W')}</dd></dl>}
          {preview.stale && <p className="pcb-analysis-warning">{uiText('ui.the_design_differs_from_the_current_board')}</p>}

          {preview.error && <p role="alert">{preview.error}</p>}
          {(result?.warnings ?? []).map((warning, i) => <p className="pcb-analysis-warning" key={i}>{warning}</p>)}
          <p>{preview.parameters?.output_xy_mm ? uiText('ui.displays_s21_s11_and_the_vertical_electric') : localizedResultAdapter(preview.extension, uiText)?.note ?? uiText('ui.no_display_adapter_is_registered_for_this')}</p>
        </>}
      </section>
    </div>
    <footer className="pcb-analysis-modal-actions">
      {selectionError && <p role="alert">{selectionError}</p>}
      <button onClick={onNew}>{uiText('ui.new_analysis')}</button><button className="pcb-analysis-run" disabled={!usable || loading || busy} onClick={async () => { if (preview && await onSelect(preview)) onClose(); }}>{busy ? uiText('ui.loading') : uiText('ui.show_on_board')}</button>
    </footer>
  </dialog>;
}
