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
      if (!r.ok) throw await apiError(r); const value = await r.json(); if (!Array.isArray(value.packages)) throw new Error('解析アプリの配布情報を読み込めません。'); return value;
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
  return <section className="pcb-analysis-runner" aria-label="解析するPC">
    <strong>{!info ? '解析PCの接続を確認中…' : info.policy.mode === 'desktop' ? desktopComputer() + 'で計算' : info.policy.mode === 'server' ? 'サーバーで計算' : 'お使いのPCで計算'}</strong>
    {info?.policy.mode === 'disabled' ? <p>新規解析は無効です。保存済みの結果は閲覧できます。</p> : <>
      {info?.policy.mode === 'desktop' && <p>「解析する」を押すと、同梱の計算プログラムが自動で起動します。</p>}
      {info?.policy.mode === 'local' && <>
        <p role="status">{info.runners.some(r => r.connected) ? 'PCランナーが接続されています。' : 'PCランナーの接続待ちです。解析ジョブは接続後に計算されます。'}</p>

        <details open={expanded} onToggle={e => setExpanded(e.currentTarget.open)}><summary>PCを接続・管理する</summary>
          <p>解析アプリを開いて接続してください。計算中はPCとアプリを起動したままにします。</p>
          <div className="pc-app-download">{app?.packages.map(p => <a key={p.platform} href={p.url} download>{({'macos-arm64':'Mac（Apple Silicon）', 'macos-x64':'Mac（Intel）', 'windows-x64':'Windows', 'linux-x64':'Ubuntu'} as Record<string, string>)[p.platform] ?? p.platform}用アプリ{p.minimum_os ? `（${p.minimum_os}）` : ''}</a>)}{app && <a href={app.launch_url}>解析アプリに接続</a>}</div>
          {appError && <p>{appError}</p>}

          <p>Windows・Ubuntuはアプリ内の「Webからの接続を登録」を一度押してください。</p>
          <details><summary>従来のDockerランナーを使う</summary>
          <ol><li>PCにPython 3.10以降とDockerを用意し、管理者から対応する解析ランナー一式を受け取ります。</li>
            <li><button disabled={busy || info.runners.length >= 3} onClick={() => void create()}>接続設定ファイルを発行</button> このプロジェクト専用・30日間有効です。</li>
            <li>ランナーのフォルダーで実行します。<pre>python3 scripts/analysis-runner.py --config /path/to/air-eda-runner.json</pre></li></ol>
          </details>
          {issued && <p role="status">接続設定をダウンロードしました。接続キーを含むため、他の人へ共有しないでください。</p>}
          {info.runners.map(r => <p key={r.id}>{r.connected ? '接続中' : '未接続'} · 発行 {new Date(r.created * 1000).toLocaleString()} · 期限 {new Date(r.expires * 1000).toLocaleDateString()} <button disabled={busy} onClick={() => void revoke(r.id)}>接続を解除</button></p>)}
        </details>
      </>}
      {info && <details><summary>実行上限と履歴</summary><p>同時 {info.policy.max_active_per_user} 件・待機を含め {info.policy.max_pending_per_user} 件まで。計算上限 {Math.floor(info.policy.max_runtime_seconds / 60)} 分、履歴は原則 {info.policy.retention_days} 日保存。</p></details>}
    </>}
    {error && <p role="alert">{error}</p>}
  </section>;
}
