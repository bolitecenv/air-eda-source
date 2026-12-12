import { useMemo, useState } from 'react';
import { useText } from '../../common/language';
import { Modal } from '../../common/Modal';
import type { NetProgressDto } from '../useBoardConnectivity';

export type PcbNetlistItem = {
  name: string;
  pins: string[];
  progress?: NetProgressDto;
};

type NetStatus = 'done' | 'partial' | 'unrouted' | 'other';
type NetFilter = 'all' | 'unrouted' | 'done';

type ClassifiedNet = {
  name: string;
  formattedPins: string[];
  progress?: NetProgressDto;
  status: NetStatus;
  pct: number | null;
};

function formatPinLabel(pin: string): string {
  const [ref, num] = pin.split(':');
  return num ? `${ref.toUpperCase()}:${num}` : pin;
}

function classifyNet(item: PcbNetlistItem): ClassifiedNet {
  const { progress } = item;
  let status: NetStatus = 'other';
  if (progress) {
    if (progress.required_segments === 0 || progress.connected_segments >= progress.required_segments) {
      status = 'done';
    } else if (progress.connected_segments > 0) {
      status = 'partial';
    } else {
      status = 'unrouted';
    }
  }
  const pct = progress
    ? progress.required_segments > 0
      ? Math.min(100, Math.round((progress.connected_segments / progress.required_segments) * 100))
      : 100
    : null;
  return {
    name: item.name,
    formattedPins: item.pins.map(formatPinLabel),
    progress,
    status,
    pct,
  };
}

function statusOrderRank(status: NetStatus): number {
  if (status === 'unrouted' || status === 'partial') return 0;
  if (status === 'done') return 1;
  return 2;
}

/** Displays overall routing completion and per-net status in the PCB editor. */
export function PcbNetlistModal({ items, onClose }: { items: PcbNetlistItem[]; onClose: () => void }) {
  const uiText = useText();
  const [filter, setFilter] = useState<NetFilter>('all');
  const [query, setQuery] = useState('');
  const [expandedNet, setExpandedNet] = useState<string | null>(null);

  const summary = useMemo(() => {
    const classified = items
      .map(classifyNet)
      .sort((a, b) => statusOrderRank(a.status) - statusOrderRank(b.status) || a.name.localeCompare(b.name));

    let totalSegments = 0;
    let connectedSegments = 0;
    let routableNetCount = 0;
    let doneNetCount = 0;
    let incompleteNetCount = 0;

    for (const net of classified) {
      if (net.progress) {
        totalSegments += net.progress.required_segments;
        connectedSegments += net.progress.connected_segments;
        if (net.progress.required_segments > 0) {
          routableNetCount += 1;
          if (net.progress.connected_segments >= net.progress.required_segments) {
            doneNetCount += 1;
          }
        }
      }
      if (net.status === 'unrouted' || net.status === 'partial') {
        incompleteNetCount += 1;
      }
    }

    const remainingSegments = Math.max(0, totalSegments - connectedSegments);
    const overallPct = totalSegments > 0 ? Math.min(100, Math.round((connectedSegments / totalSegments) * 100)) : null;

    return {
      classified,
      totalSegments,
      connectedSegments,
      remainingSegments,
      overallPct,
      routableNetCount,
      doneNetCount,
      incompleteNetCount,
    };
  }, [items]);

  const filteredNets = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return summary.classified.filter((net) => {
      if (filter === 'unrouted' && net.status !== 'unrouted' && net.status !== 'partial') return false;
      if (filter === 'done' && net.status !== 'done') return false;
      if (!needle) return true;
      return (
        net.name.toLowerCase().includes(needle)
        || net.formattedPins.some((pin) => pin.toLowerCase().includes(needle))
      );
    });
  }, [summary.classified, filter, query]);

  const isComplete = summary.overallPct === 100;

  return (
    <Modal title={uiText('ネットリスト', 'Netlist')} onClose={onClose} className="pcb-netlist-dialog project-light">
      <div className="pcb-netlist-summary">
        <div className="pcb-netlist-summary-top">
          <div>
            <span className="pcb-netlist-summary-label">
              {uiText('全体の配線進捗', 'Overall routing progress')}
            </span>
            <span className="pcb-netlist-summary-sub">
              {summary.routableNetCount > 0
                ? uiText(`${summary.doneNetCount} / ${summary.routableNetCount} ネット完了`, `${summary.doneNetCount} / ${summary.routableNetCount} nets routed`)
                : uiText(`${items.length} ネット`, `${items.length} nets`)}
            </span>
          </div>
          <span className={`pcb-netlist-summary-pct${isComplete ? ' is-complete' : ''}`}>
            {summary.overallPct !== null ? `${summary.overallPct}%` : '—'}
          </span>
        </div>
        <div className="pcb-netlist-summary-bar" aria-hidden="true">
          <span
            className={`pcb-netlist-summary-fill${isComplete ? ' is-complete' : ''}`}
            style={{ width: `${summary.overallPct ?? 0}%` }}
          />
        </div>
        <div className="pcb-netlist-summary-stats">
          {summary.totalSegments > 0 ? (
            <>
              <span>
                {uiText(
                  `接続済み ${summary.connectedSegments} / ${summary.totalSegments}`,
                  `${summary.connectedSegments} / ${summary.totalSegments} connected`,
                )}
              </span>
              {summary.remainingSegments > 0 ? (
                <span>
                  {uiText(`未配線 ${summary.remainingSegments}`, `${summary.remainingSegments} unrouted`)}
                </span>
              ) : (
                <span className="is-complete">{uiText('すべて配線済み', 'All routed')}</span>
              )}
            </>
          ) : (
            <span>{uiText(`全 ${items.length} ネット`, `${items.length} nets total`)}</span>
          )}
        </div>
      </div>

      <div className="pcb-netlist-toolbar">
        <div className="pcb-netlist-filters" role="tablist" aria-label={uiText('ネット絞り込み', 'Filter nets')}>
          {(
            [
              { id: 'all', label: uiText('すべて', 'All'), count: items.length },
              { id: 'unrouted', label: uiText('未配線', 'Unrouted'), count: summary.incompleteNetCount },
              { id: 'done', label: uiText('完了', 'Done'), count: summary.doneNetCount },
            ] as const
          ).map((tab) => (
            <button
              key={tab.id}
              type="button"
              role="tab"
              aria-selected={filter === tab.id}
              className={filter === tab.id ? 'is-active' : undefined}
              onClick={() => setFilter(tab.id)}
            >
              <span>{tab.label}</span>
              <span className="pcb-netlist-filter-count">{tab.count}</span>
            </button>
          ))}
        </div>
        <input
          type="search"
          className="pcb-netlist-search"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={uiText('ネット・ピンを検索', 'Search nets or pins')}
          aria-label={uiText('ネットを検索', 'Search nets')}
        />
      </div>

      <div className="pcb-netlist-body">
        {items.length === 0 ? (
          <p className="pcb-netlist-empty">{uiText('ネットがありません', 'No nets')}</p>
        ) : filteredNets.length === 0 ? (
          <p className="pcb-netlist-empty">{uiText('一致するネットがありません', 'No matching nets')}</p>
        ) : (
          <div className="pcb-netlist-list">
            {filteredNets.map((net) => {
              const hasPins = net.formattedPins.length > 0;
              const isExpanded = expandedNet === net.name;
              const pinText = net.formattedPins.join(' · ');
              const content = (
                <>
                  <span className={`pcb-netlist-dot is-${net.status}`} aria-hidden="true" />
                  <div className="pcb-netlist-row-main">
                    <span className="pcb-netlist-net">{net.name}</span>
                    {hasPins ? (
                      <span
                        className={`pcb-netlist-pins${isExpanded ? ' is-expanded' : ''}`}
                        title={isExpanded ? undefined : net.formattedPins.join(', ')}
                      >
                        {pinText}
                      </span>
                    ) : null}
                  </div>
                  <div className="pcb-netlist-row-progress">
                    {net.progress ? (
                      <>
                        <span className={`pcb-netlist-ratio is-${net.status}`}>
                          {net.progress.connected_segments}/{net.progress.required_segments}
                        </span>
                        <div className="pcb-netlist-bar" aria-hidden="true">
                          <span
                            className={`pcb-netlist-bar-fill is-${net.status}`}
                            style={{ width: `${net.pct ?? 0}%` }}
                          />
                        </div>
                      </>
                    ) : (
                      <span className="pcb-netlist-muted">—</span>
                    )}
                  </div>
                </>
              );

              return hasPins ? (
                <button
                  key={net.name}
                  type="button"
                  className="pcb-netlist-row"
                  aria-expanded={isExpanded}
                  onClick={() => setExpandedNet((cur) => (cur === net.name ? null : net.name))}
                >
                  {content}
                </button>
              ) : (
                <div key={net.name} className="pcb-netlist-row is-static">
                  {content}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </Modal>
  );
}
