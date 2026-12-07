import { useEffect, useState } from 'react';
import { WorkspaceDialog } from '../project/WorkspaceDialog';

export type UpdateState = {
  version: string; channel: 'stable' | 'preview'; running: string;
  available?: string; notes?: string; ready: boolean; busy: boolean; checked: boolean; error: string;
  migration?: {running: string; canonical: string; installed?: string; old: string[]};
};
export type UpdateAction = 'status' | 'check' | 'download' | 'install' | 'stable' | 'preview' | 'canonical' | 'migrate';

export function DesktopUpdates() {
  const desktop = window.airDesktop;
  const [state, setState] = useState<UpdateState>();
  const [open, setOpen] = useState(false);
  const [failure, setFailure] = useState('');
  useEffect(() => {
    if (!desktop?.update) return;
    let active = true;
    const stop = desktop.onUpdate(value => { if (active) setState(value); });
    const stopMenu = desktop.onUpdateOpen(() => setOpen(true));
    desktop.update('status').then(value => { if (active) setState(value); }).catch(e => setFailure(e.message));
    return () => { active = false; stop(); stopMenu(); };
  }, [desktop]);
  if (!desktop?.update) return null;
  async function run(action: UpdateAction) {
    setFailure('');
    try { setState(await desktop!.update(action)); }
    catch (e) { setFailure((e as Error).message); }
  }
  const location = state?.migration;
  const outside = location && location.running !== location.canonical;
  return <>
    <header className="desktop-titlebar">
      <div className="desktop-titlebar-inner"><span className="desktop-window-name">AIR-eda</span>
        <button className="desktop-version" title={state?.available ? `v${state.available} に更新` : 'バージョンと更新を確認'}
          aria-haspopup="dialog" onClick={() => setOpen(true)}>
          {state ? `v${state.version}` : 'バージョン'}
          {state?.available && <strong>更新あり</strong>}
        </button>
      </div>
    </header>
    {open && <WorkspaceDialog title="AIR-eda について" onClose={() => setOpen(false)}>
      <div className="air-updates">
        {state && <>
          <p><strong>AIR-eda {state.version}</strong><br/><small>{state.running}</small></p>
          <label>更新チャンネル <select value={state.channel} disabled={state.busy} onChange={e => void run(e.target.value as UpdateAction)}>
            <option value="stable">安定版</option><option value="preview">プレビュー版を含む</option>
          </select></label>
          {outside && <p>標準のインストール先は {location.canonical} です。{location.installed ?
            <button disabled={state.busy} onClick={() => void run('canonical')}>インストール済みのAIR-edaを開く</button> : 'PKGからインストールしてください。'}</p>}
          {!!location?.old.length && <div><p>次の旧版は退避できます。今後の起動先は {location.canonical} です。</p>
            <ul>{location.old.map(p => <li key={p}>{p}</li>)}</ul>
            <button disabled={state.busy} onClick={() => void run('migrate')}>旧版を退避して起動先を統一</button></div>}
          <button disabled={state.busy} onClick={() => void run('check')}>アップデートを確認</button>
          {state.busy && <p role="status">処理中…</p>}
          {!state.busy && !state.error && state.checked && !state.available && <p role="status">この環境で利用できる新しい版はありません。</p>}
          {state.available && <section><h3>{state.version} → {state.available}</h3>
            <p className="air-release-notes">{state.notes}</p>
            {state.ready ? <button disabled={state.busy} onClick={() => void run('install')}>終了して更新する</button> :
              <button disabled={state.busy} onClick={() => void run('download')}>更新をダウンロード</button>}
            {state.ready && <p>編集中の設計を保存し、ホームで更新を適用してください。</p>}
          </section>}
        </>}
        {(failure || state?.error) && <p role="alert">{failure || state?.error}</p>}
      </div>
    </WorkspaceDialog>}
  </>;
}
