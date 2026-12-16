import { useEffect, useState } from 'react';
import { useText } from '../common/language';
import { workspaceApi, type ProjectSummary } from '../project/workspaceApi';

type Assignment = {
  session: string; agent: string; project_id: string; busy: boolean; last: string;
  scope: { nets: string[]; area?: number[] | null };
};
type Monitor = { sessions: Assignment[]; compute: { limit: number; free: number | null } };

export function AgentMonitor({ projects, onOpen }: {
  projects: ProjectSummary[]; onOpen: (id: string) => void;
}) {
  const t = useText();
  const [data, setData] = useState<Monitor>();
  const [offline, setOffline] = useState(false);
  useEffect(() => {
    let disposed = false;
    let timer: number;
    async function poll() {
      if (!document.hidden) {
        try {
          const next = await workspaceApi<Monitor>('/api/v1/agent-sessions');
          if (!disposed) { setData(next); setOffline(false); }
        } catch { if (!disposed) setOffline(true); }
      }
      if (!disposed) timer = window.setTimeout(poll, 3000);
    }
    void poll();
    return () => { disposed = true; window.clearTimeout(timer); };
  }, []);
  if (!data?.sessions?.length) return null;
  const { sessions, compute } = data;
  return <section className="agent-monitor" aria-label={t('AIエージェント', 'AI agents')}>
    <header><strong>{t('AIエージェント', 'AI agents')} · {sessions.length}</strong>
      <span>{offline ? t('更新停止中', 'Updates paused') : compute.limit
        ? t('探索の空き枠', 'Free search slots') + ' ' + compute.free + ' / ' + compute.limit
        : t('探索数の制限なし', 'No search limit')}</span>
    </header>
    {[...sessions].sort((a,b) => a.session.localeCompare(b.session)).map(s => {
      const p = projects.find(v => v.id === s.project_id);
      const area = s.scope.area?.map(v => +(v / 10).toFixed(3)).join(', ');
      const scope = [s.scope.nets.join(', '), area && '[' + area + '] mm'].filter(Boolean).join(' · ');
      return <div className="agent-row" key={s.session}>
        <strong title={s.session}>{s.agent}</strong>
        <button type="button" title={s.project_id} disabled={!p} onClick={() => onOpen(s.project_id)}>
          {p?.name || s.project_id}
        </button>
        <span title={scope}>{scope || t('基板全体', 'Whole board')}</span>
        <span data-busy={s.busy && !offline} title={s.last}>
          {offline ? '—' : s.busy ? t('実行中', 'Running') : t('待機中', 'Idle')}
          {s.last && ' · ' + s.last}
        </span>
      </div>;
    })}
  </section>;
}
