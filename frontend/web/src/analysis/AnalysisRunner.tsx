import { useText } from '../common/language';
import { downloadJson } from '../common/downloadFiles';
import { useEffect, useState } from 'react';
import './pc-app.css';
import { apiError } from '../common/projectTransfer';
export type AnalysisExecution = { mode: 'desktop' | 'local' | 'server' | 'disabled'; max_active_per_user: number; max_pending_per_user: number; max_runtime_seconds: number; retention_days: number };
type Runner = { id: string; created: number; expires: number; connected: boolean };
type Info = { runners: Runner[]; policy: AnalysisExecution };
export function desktopComputer() {
  return navigator.platform.startsWith('Mac') ? 'このMac' : 'このPC';
}
export function AnalysisRunner({ projectId, active, initiallyExpanded = false }: { projectId: string; active: boolean; initiallyExpanded?: boolean }) {
  const uiText = useText();
  const [expanded, setExpanded] = useState(initiallyExpanded);
  useEffect(() => { if (active && initiallyExpanded) setExpanded(true); }, [active, initiallyExpanded]);
  const [info, setInfo] = useState<Info | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [issued, setIssued] = useState(false);
  const [app, setApp] = useState<{ packages: Array<{ platform: string; url: string; minimum_os?: string }>; launch_url: string } | null>(null);
  const [appError, setAppError] = useState('');
  useEffect(() => {
    setApp(null); setAppError('');
    if (!active || info?.policy.mode !== 'local') return;
    const abort = new AbortController();
    void fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/analysis/pc-app`, { signal: abort.signal }).then(async r => {
      if (!r.ok) throw await apiError(r); const value = await r.json(); if (!Array.isArray(value.packages)) throw new Error(uiText('ui.could_not_load_download_information_for_the')); return value;
    }).then(v => { if (!abort.signal.aborted) setApp(v); }).catch(e => { if (!abort.signal.aborted) setAppError(e.message); });
    return () => abort.abort();
  }, [projectId, active, info?.policy.mode]);
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}/analysis/runners`;
  useEffect(() => {
    setInfo(null); setError(''); setIssued(false);
    if (!active) return;
    const abort = new AbortController();
    let pending = false;
    async function load() {
      if (pending || document.hidden) return;
      pending = true;
      try {
        const response = await fetch(base, { signal: abort.signal });
        if (!response.ok) throw await apiError(response);
        const value = await response.json() as Info;
        if (!abort.signal.aborted) { setInfo(value); setError(''); }
      } catch (e) { if (!abort.signal.aborted) setError(e instanceof Error ? e.message : String(e)); }
      finally { pending = false; }
    }
    void load();
    const timer = window.setInterval(() => void load(), 10000);
    return () => { abort.abort(); window.clearInterval(timer); };
  }, [base, active]);
  async function create() {
    setBusy(true); setError('');
    try {
      const response = await fetch(base, { method: 'POST' });
      if (!response.ok) throw await apiError(response);
      const key = await response.json();
      const config = { server: window.location.origin, ...key };
      downloadJson(config, 'air-eda-runner.json');
      setIssued(true);
      setInfo(old => old ? { ...old, runners: [{ id: key.id, created: Date.now() / 1000, expires: key.expires, connected: false }, ...old.runners] } : old);
    } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  }
  async function revoke(id: string) {
    setBusy(true); setError('');
    try {
      const response = await fetch(`${base}/${encodeURIComponent(id)}`, { method: 'DELETE' });
      if (!response.ok) throw await apiError(response);
      setInfo(old => old ? { ...old, runners: old.runners.filter(r => r.id !== id) } : old);
    } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  }
  if (!active) return null;
  return <section className="pcb-analysis-runner" aria-label={uiText('ui.analysis_computer')}>
    <strong>{!info ? uiText('ui.checking_the_analysis_computer_connection') : info.policy.mode === 'desktop' ? uiText('ui.compute_on_this_computer', desktopComputer()) : info.policy.mode === 'server' ? uiText('ui.compute_on_server') : uiText('ui.compute_on_your_computer')}</strong>
    {info?.policy.mode === 'disabled' ? <p>{uiText('ui.new_analyses_are_disabled_saved_results_are')}</p> : <>
      {info?.policy.mode === 'desktop' && <p>{uiText('ui.run_an_analysis_to_start_the_bundled')}</p>}
      {info?.policy.mode === 'local' && <>
        <p role="status">{info.runners.some(r => r.connected) ? uiText('ui.the_analysis_runner_is_connected') : uiText('ui.waiting_for_the_analysis_runner_jobs_will')}</p>

        <details open={expanded} onToggle={e => setExpanded(e.currentTarget.open)}><summary>{uiText('ui.connect_and_manage_a_computer')}</summary>
          <p>{uiText('ui.open_the_analysis_app_and_connect_it')}</p>
          <div className="pc-app-download">{app?.packages.map(p => {
            const platforms: Record<string, string> = {
              'macos-arm64': uiText('ui.mac_apple_silicon'),
              'macos-x64': uiText('ui.mac_intel'),
              'windows-x64': 'Windows', 'linux-x64': 'Ubuntu',
            };
            const platform = platforms[p.platform] ?? p.platform;
            return <a key={p.platform} href={p.url} download>
              {uiText('ui.app_for_0', platform)}
              {p.minimum_os && uiText('ui.0', p.minimum_os)}
            </a>;
          })}{app && <a href={app.launch_url}>{uiText('ui.connect_analysis_app')}</a>}</div>
          {appError && <p>{appError}</p>}

          <p>{uiText('ui.on_windows_or_ubuntu_select_register_web')}</p>
          <details><summary>{uiText('ui.use_the_legacy_docker_runner')}</summary>
          <ol><li>{uiText('ui.install_python_3_10_or_later_and')}</li>
            <li><button disabled={busy || info.runners.length >= 3} onClick={() => void create()}>{uiText('ui.download_connection_settings')}</button> {uiText('ui.valid_for_this_project_for_30_days')}</li>
            <li>{uiText('ui.run_this_command_in_the_runner_folder')}<pre>python3 scripts/analysis-runner.py --config /path/to/air-eda-runner.json</pre></li></ol>
          </details>
          {issued && <p role="status">{uiText('ui.connection_settings_downloaded_keep_this_file_private')}</p>}
          {info.runners.map(r => <p key={r.id}>{r.connected ? uiText('ui.connected') : uiText('ui.disconnected')} {uiText('ui.issued')} {new Date(r.created * 1000).toLocaleString(uiText('ui.en_us'))} {uiText('ui.expires')} {new Date(r.expires * 1000).toLocaleDateString(uiText('ui.en_us'))} <button disabled={busy} onClick={() => void revoke(r.id)}>{uiText('ui.disconnect')}</button></p>)}
        </details>
      </>}
      {info && <details><summary>{uiText('ui.execution_limits_and_history')}</summary><p>{uiText('ui.concurrent_jobs')} {info.policy.max_active_per_user} {uiText('ui.total_including_queued_jobs')} {info.policy.max_pending_per_user} {uiText('ui.time_limit')} {Math.floor(info.policy.max_runtime_seconds / 60)} {uiText('ui.minutes_typical_retention')} {info.policy.retention_days} {uiText('ui.days')}</p></details>}
    </>}
    {error && <p role="alert">{error}</p>}
  </section>;
}
