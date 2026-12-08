import { useText } from '../../common/language';
import type { usePcbController } from '../usePcbController';

type Controller = ReturnType<typeof usePcbController>;

export function PcbAutoRoutePanel({ controller }: { controller: Controller }) {
  const uiText = useText();
  return (
    <>
      <h4 className="pcb-right-nav-subtitle">Auto-Route</h4>
      <div className="pcb-setting-stack">
        <label className="pcb-setting-row" htmlFor="pcb-auto-route-mode">
          <span>Mode</span>
          <select
            id="pcb-auto-route-mode"
            className="pcb-setting-input"
            value={controller.autoRouteMode}
            onChange={(event) => controller.setAutoRouteMode(event.target.value as 'astar')}
          >
            <option value="astar">A* (obstacle-avoiding)</option>
          </select>
        </label>
        <label className="pcb-setting-toggle" htmlFor="pcb-auto-route-multi-layer">
          <input
            id="pcb-auto-route-multi-layer"
            type="checkbox"
            checked={controller.autoRouteMultiLayer}
            onChange={(event) => controller.setAutoRouteMultiLayer(event.target.checked)}
          />
          <span>Multi-layer routing</span>
        </label>
        <label className="pcb-setting-toggle" htmlFor="pcb-auto-route-optimize">
          <input
            id="pcb-auto-route-optimize"
            type="checkbox"
            checked={controller.autoRouteOptimize}
            onChange={(event) => controller.setAutoRouteOptimize(event.target.checked)}
          />
          <span>Optimize tracks</span>
        </label>
        <label className="pcb-setting-row" htmlFor="pcb-auto-route-trials">
          <span>{uiText('試行パターン数', 'Routing attempts')}</span>
          <input
            id="pcb-auto-route-trials"
            className="pcb-setting-input"
            type="number"
            min="1"
            max="8"
            step="1"
            value={controller.autoRouteTrials}
            disabled={!controller.autoRouteOptimize}
            title="接続順序を変えたパターンを並列で試し、最良スコアの配線を採用します（optimize 有効時）"
            onChange={(event) =>
              controller.setAutoRouteTrials(Math.min(8, Math.max(1, Number(event.target.value) || 4)))
            }
          />
        </label>
        <div className="pcb-length-target">
          <label className="pcb-setting-row" htmlFor="pcb-route-length-target">
            <span>等長 target (mm)</span>
            <input
              id="pcb-route-length-target"
              className="pcb-text-input"
              value={controller.lengthTarget}
              onChange={(event) => controller.setLengthTarget(event.target.value)}
              placeholder="empty = shortest"
              title="設定すると、対象ネットをこの長さに揃えて配線します（長さ指定ルーティング）"
            />
          </label>
          <label className="pcb-setting-row" htmlFor="pcb-route-length-nets">
            <span>{uiText('対象ネット', 'Target nets')}</span>
            <input
              id="pcb-route-length-nets"
              className="pcb-text-input"
              value={controller.lengthTargetNets}
              onChange={(event) => controller.setLengthTargetNets(event.target.value)}
              placeholder="prefix (e.g. SD_)"
            />
          </label>
        </div>
        <button
          type="button"
          className="pcb-sync-button pcb-sync-button-primary"
          onClick={controller.autoRoute}
          disabled={controller.autoRouteRunning || controller.ratsnestConnectionCount === 0}
          title={
            controller.autoRouteRunning
              ? 'Auto-route is running…'
              : controller.ratsnestConnectionCount === 0
                ? 'No unrouted connections (place parts and connect nets first)'
                : `Route ${controller.ratsnestConnectionCount} remaining connection(s)`
          }
        >
          {controller.autoRouteRunning
            ? '配線中…'
            : `Run Auto-Route${controller.ratsnestConnectionCount > 0 ? ` (${controller.ratsnestConnectionCount})` : ''}`}
        </button>
        {controller.autoRouteRunning ? <button type="button" className="pcb-sync-button" onClick={controller.cancelAutoRoute}>{uiText('計算を中止', 'Cancel computation')}</button> : null}
        <div className="pcb-setting-group">
          <h4>{uiText('選択部品の移動と再配線', 'Move and reroute selected parts')}</h4>
          <label className="pcb-setting-row"><span>{uiText('対象', 'Target')}</span><select aria-label={uiText('移動後の配線対象', 'Reroute after move')} value={controller.repairMode} onChange={e => controller.setRepairMode(e.target.value as 'move_repair' | 'placement_route')}>
            <option value="move_repair">{uiText('移動する部品のネット', 'Nets on moved parts')}</option><option value="placement_route">{uiText('基板全体', 'Entire board')}</option>
          </select></label>
          <label className="pcb-setting-row"><span>移動 X (mm)</span><input aria-label="移動 X (mm)" className="pcb-setting-input" type="number" step="0.1" value={controller.repairDx} onChange={e => controller.setRepairDx(e.target.value)} /></label>
          <label className="pcb-setting-row"><span>移動 Y (mm)</span><input aria-label="移動 Y (mm)" className="pcb-setting-input" type="number" step="0.1" value={controller.repairDy} onChange={e => controller.setRepairDy(e.target.value)} /></label>
          <button type="button" className="pcb-sync-button" disabled={controller.repairBusy || !controller.selectedPartIds.length} onClick={controller.previewPlacementRepair}>{uiText('配置と配線をプレビュー', 'Preview placement and routing')}</button>
          {controller.repairBusy ? <button type="button" className="pcb-sync-button" onClick={controller.cancelPlacementRepair}>{uiText('計算を中止', 'Cancel computation')}</button> : null}
          {controller.repairPlan ? <>
            <p>{controller.repairPlan.preview.safe_to_apply ? '検証済みの候補です' : '接続性またはデザインルールに問題があります'}</p>
            {controller.repairPreviewMoves.map(move => <p key={move.refdes}>{move.refdes}: X {((move.x ?? 0) / 10).toFixed(2)} / Y {((move.y ?? 0) / 10).toFixed(2)} mm</p>)}
            <p>追加配線 {controller.repairPreviewTraces.length} 本</p>
            <button type="button" className="pcb-sync-button pcb-sync-button-primary" disabled={controller.repairBusy || !controller.repairPlan.preview.safe_to_apply} onClick={controller.applyPlacementRepair}>{uiText('配置と配線を適用', 'Apply placement and routing')}</button>
          </> : null}
        </div>
        {controller.autoRouteProgress ? (
          <div className="pcb-auto-route-status" role="status" aria-live="polite">
            <div className="pcb-auto-route-status-row pcb-auto-route-status-message">
              <span
                className={`pcb-auto-route-dot ${controller.autoRouteProgress.running ? 'pcb-auto-route-dot-on' : 'pcb-auto-route-dot-off'}`}
              />
              <span>{controller.autoRouteProgress.message || controller.autoRouteProgress.status}</span>
            </div>
            {controller.autoRouteProgress.running ? (
              <>
                <div className="pcb-auto-route-status-row">
                  <span>{uiText('接続', 'Connections')}</span>
                  <span>
                    {controller.autoRouteProgress.routed}/{controller.autoRouteProgress.total_conns} 配線済み · ステップ{' '}
                    {controller.autoRouteProgress.step}/{controller.autoRouteProgress.total_steps}
                  </span>
                </div>
                {controller.autoRouteProgress.trials > 1 ? (
                  <div className="pcb-auto-route-status-row">
                    <span>試行</span>
                    <span>
                      {controller.autoRouteProgress.trial}/{controller.autoRouteProgress.trials} パターン比較中
                    </span>
                  </div>
                ) : null}
                <div className="pcb-auto-route-status-row">
                  <span>並列</span>
                  <span>{controller.autoRouteProgress.threads} スレッド (Rayon)</span>
                </div>
                <div className="pcb-auto-route-status-row">
                  <span>経過</span>
                  <span>{(controller.autoRouteProgress.elapsed_ms / 1000).toFixed(1)}s</span>
                </div>
                {controller.autoRouteProgress.current_net ? (
                  <div className="pcb-auto-route-status-row">
                    <span>現在</span>
                    <span>{controller.autoRouteProgress.current_net}</span>
                  </div>
                ) : null}
                {controller.autoRouteProgress.total_steps > 0 ? (
                  <div className="pcb-auto-route-bar">
                    <span
                      style={{
                        width: `${Math.min(
                          100,
                          Math.round((controller.autoRouteProgress.step / controller.autoRouteProgress.total_steps) * 100),
                        )}%`,
                      }}
                    />
                  </div>
                ) : null}
              </>
            ) : null}
          </div>
        ) : null}
      </div>
    </>
  );
}
