import { useText } from '../common/language';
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
      if (!r.ok) throw await apiError(r); const value = await r.json(); if (!Array.isArray(value.packages)) throw new Error(uiText('解析アプリの配布情報を読み込めません。', 'Could not load download information for the analysis app.')); return value;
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
      const url = URL.createObjectURL(new Blob([JSON.stringify(config, null, 2)], { type: 'application/json' }));
      const a = document.createElement('a'); a.href = url; a.download = 'air-eda-runner.json'; a.click();
      window.setTimeout(() => URL.revokeObjectURL(url), 1000);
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
  return <section className="pcb-analysis-runner" aria-label={uiText('解析するPC', 'Analysis computer')}>
    <strong>{!info ? uiText('解析PCの接続を確認中…', 'Checking the analysis computer connection…') : info.policy.mode === 'desktop' ? uiText(desktopComputer() + 'で計算', 'Compute on this computer') : info.policy.mode === 'server' ? uiText('サーバーで計算', 'Compute on server') : uiText('お使いのPCで計算', 'Compute on your computer')}</strong>
    {info?.policy.mode === 'disabled' ? <p>{uiText('新規解析は無効です。保存済みの結果は閲覧できます。', 'New analyses are disabled. Saved results are available to view.')}</p> : <>
      {info?.policy.mode === 'desktop' && <p>{uiText('「解析する」を押すと、同梱の計算プログラムが自動で起動します。', 'Run an analysis to start the bundled solver.')}</p>}
      {info?.policy.mode === 'local' && <>
        <p role="status">{info.runners.some(r => r.connected) ? uiText('PCランナーが接続されています。', 'The analysis runner is connected.') : uiText('PCランナーの接続待ちです。解析ジョブは接続後に計算されます。', 'Waiting for the analysis runner. Jobs will start when your computer connects.')}</p>

        <details open={expanded} onToggle={e => setExpanded(e.currentTarget.open)}><summary>{uiText('PCを接続・管理する', 'Connect and manage a computer')}</summary>
          <p>{uiText('解析アプリを開いて接続してください。計算中はPCとアプリを起動したままにします。', 'Open the analysis app and connect it. Keep both the computer and the app running during computation.')}</p>
          <div className="pc-app-download">{app?.packages.map(p => {
            const platforms: Record<string, string> = {
              'macos-arm64': uiText('Mac（Apple Silicon）', 'Mac (Apple Silicon)'),
              'macos-x64': uiText('Mac（Intel）', 'Mac (Intel)'),
              'windows-x64': 'Windows', 'linux-x64': 'Ubuntu',
            };
            const platform = platforms[p.platform] ?? p.platform;
            return <a key={p.platform} href={p.url} download>
              {uiText(`${platform}用アプリ`, `App for ${platform}`)}
              {p.minimum_os && uiText(`（${p.minimum_os}）`, ` (${p.minimum_os})`)}
            </a>;
          })}{app && <a href={app.launch_url}>{uiText('解析アプリに接続', 'Connect analysis app')}</a>}</div>
          {appError && <p>{appError}</p>}

          <p>{uiText('Windows・Ubuntuはアプリ内の「Webからの接続を登録」を一度押してください。', 'On Windows or Ubuntu, select “Register web connection” once in the app.')}</p>
          <details><summary>{uiText('従来のDockerランナーを使う', 'Use the legacy Docker runner')}</summary>
          <ol><li>{uiText('PCにPython 3.10以降とDockerを用意し、管理者から対応する解析ランナー一式を受け取ります。', 'Install Python 3.10 or later and Docker on your computer, and obtain the matching analysis runner from your administrator.')}</li>
            <li><button disabled={busy || info.runners.length >= 3} onClick={() => void create()}>{uiText('接続設定ファイルを発行', 'Download connection settings')}</button> {uiText('このプロジェクト専用・30日間有効です。', 'Valid for this project for 30 days.')}</li>
            <li>{uiText('ランナーのフォルダーで実行します。', 'Run this command in the runner folder.')}<pre>python3 scripts/analysis-runner.py --config /path/to/air-eda-runner.json</pre></li></ol>
          </details>
          {issued && <p role="status">{uiText('接続設定をダウンロードしました。接続キーを含むため、他の人へ共有しないでください。', 'Connection settings downloaded. Keep this file private because it contains a connection key.')}</p>}
          {info.runners.map(r => <p key={r.id}>{r.connected ? uiText('接続中', 'Connected') : uiText('未接続', 'Disconnected')} {uiText('· 発行', '· Issued')} {new Date(r.created * 1000).toLocaleString(uiText('ja-JP', 'en-US'))} {uiText('· 期限', '· Expires')} {new Date(r.expires * 1000).toLocaleDateString(uiText('ja-JP', 'en-US'))} <button disabled={busy} onClick={() => void revoke(r.id)}>{uiText('接続を解除', 'Disconnect')}</button></p>)}
        </details>
      </>}
      {info && <details><summary>{uiText('実行上限と履歴', 'Execution limits and history')}</summary><p>{uiText('同時', 'Concurrent jobs:')} {info.policy.max_active_per_user} {uiText('件・待機を含め', '· Total including queued jobs:')} {info.policy.max_pending_per_user} {uiText('件まで。計算上限', '· Time limit:')} {Math.floor(info.policy.max_runtime_seconds / 60)} {uiText('分、履歴は原則', 'minutes · Typical retention:')} {info.policy.retention_days} {uiText('日保存。', 'days')}</p></details>}
    </>}
    {error && <p role="alert">{error}</p>}
  </section>;
}
