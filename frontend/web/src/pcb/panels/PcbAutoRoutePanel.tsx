import { useLabel } from '../../common/labels';
import { useText } from '../../common/language';
import type { usePcbController } from '../usePcbController';

type Controller = ReturnType<typeof usePcbController>;

export function PcbAutoRoutePanel({ controller }: { controller: Controller }) {
  const labelText = useLabel();
  const uiText = useText();
  return (
    <>
      <h4 className="pcb-right-nav-subtitle">{labelText('autoRoute')}</h4>
      <div className="pcb-setting-stack">
        <label className="pcb-setting-row" htmlFor="pcb-auto-route-mode">
          <span>{labelText('mode')}</span>
          <select
            id="pcb-auto-route-mode"
            className="pcb-setting-input"
            value={controller.autoRouteMode}
            onChange={(event) => controller.setAutoRouteMode(event.target.value as 'astar')}
          >
            <option value="astar">{labelText('aObstacleAvoiding')}</option>
          </select>
        </label>
        <label
          className="pcb-setting-toggle"
          htmlFor="pcb-auto-route-unrouted-only"
          title={uiText(
            'すでに配線済みのネットを保持し、未接続があるネットだけを自動配線します',
            'Keep already-routed nets intact and route only nets with open connections',
          )}
        >
          <input
            id="pcb-auto-route-unrouted-only"
            type="checkbox"
            checked={controller.autoRouteUnroutedOnly}
            onChange={(event) => controller.setAutoRouteUnroutedOnly(event.target.checked)}
          />
          <span>{uiText('未配線ネットのみ配線', 'Route unrouted nets only')}</span>
        </label>
        <label className="pcb-setting-toggle" htmlFor="pcb-auto-route-multi-layer">
          <input
            id="pcb-auto-route-multi-layer"
            type="checkbox"
            checked={controller.autoRouteMultiLayer}
            onChange={(event) => controller.setAutoRouteMultiLayer(event.target.checked)}
          />
          <span>{labelText('multiLayerRouting')}</span>
        </label>
        <label className="pcb-setting-toggle" htmlFor="pcb-auto-route-optimize">
          <input
            id="pcb-auto-route-optimize"
            type="checkbox"
            checked={controller.autoRouteOptimize}
            onChange={(event) => controller.setAutoRouteOptimize(event.target.checked)}
          />
          <span>{labelText('optimizeTracks')}</span>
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
            title={uiText('接続順序を変えたパターンを並列で試し、最良スコアの配線を採用します（optimize 有効時）', 'Tries connection orders in parallel and picks the best-scoring route (when optimize is enabled)')}
            onChange={(event) =>
              controller.setAutoRouteTrials(Math.min(8, Math.max(1, Number(event.target.value) || 4)))
            }
          />
        </label>
        <div className="pcb-length-target">
          <label className="pcb-setting-row" htmlFor="pcb-route-length-target">
            <span>{uiText('等長 target (mm)', 'Target length (mm)')}</span>
            <input
              id="pcb-route-length-target"
              className="pcb-text-input"
              value={controller.lengthTarget}
              onChange={(event) => controller.setLengthTarget(event.target.value)}
              placeholder={labelText('emptyShortest')}
              title={uiText('設定すると、対象ネットをこの長さに揃えて配線します（長さ指定ルーティング）', 'When set, routes target nets to match this length')}
            />
          </label>
          <label className="pcb-setting-row" htmlFor="pcb-route-length-nets">
            <span>{uiText('対象ネット', 'Target nets')}</span>
            <input
              id="pcb-route-length-nets"
              className="pcb-text-input"
              value={controller.lengthTargetNets}
              onChange={(event) => controller.setLengthTargetNets(event.target.value)}
              placeholder={labelText('prefixEGSD')}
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
            ? uiText('配線中…', 'Routing…')
            : `Run Auto-Route${controller.ratsnestConnectionCount > 0 ? ` (${controller.ratsnestConnectionCount})` : ''}`}
        </button>
        {controller.autoRouteRunning ? <button type="button" className="pcb-sync-button" onClick={controller.cancelAutoRoute}>{uiText('計算を中止', 'Cancel computation')}</button> : null}
        <button
          type="button"
          className="pcb-sync-button"
          disabled={controller.autoRouteRunning || controller.unconnectedCopperCount === 0}
          title={uiText('パッドやベタにつながっていない途切れ配線・孤立ビアを一括消去します', 'Remove dangling traces and isolated vias not connected to pads or pours')}
          onClick={controller.cleanupUnconnectedCopper}
        >
          {uiText(`未接続配線を消去 (${controller.unconnectedCopperCount})`, `Clean up unconnected traces (${controller.unconnectedCopperCount})`)}
        </button>
        <div className="pcb-setting-group">
          <h4>{uiText('選択部品の移動と再配線', 'Move and reroute selected parts')}</h4>
          <label className="pcb-setting-row"><span>{uiText('対象', 'Target')}</span><select aria-label={uiText('移動後の配線対象', 'Reroute after move')} value={controller.repairMode} onChange={e => controller.setRepairMode(e.target.value as 'move_repair' | 'placement_route')}>
            <option value="move_repair">{uiText('移動する部品のネット', 'Nets on moved parts')}</option><option value="placement_route">{uiText('基板全体', 'Entire board')}</option>
          </select></label>
          <label className="pcb-setting-row"><span>{uiText('移動 X (mm)', 'Move X (mm)')}</span><input aria-label={uiText('移動 X (mm)', 'Move X (mm)')} className="pcb-setting-input" type="number" step="0.1" value={controller.repairDx} onChange={e => controller.setRepairDx(e.target.value)} /></label>
          <label className="pcb-setting-row"><span>{uiText('移動 Y (mm)', 'Move Y (mm)')}</span><input aria-label={uiText('移動 Y (mm)', 'Move Y (mm)')} className="pcb-setting-input" type="number" step="0.1" value={controller.repairDy} onChange={e => controller.setRepairDy(e.target.value)} /></label>
          <button type="button" className="pcb-sync-button" disabled={controller.repairBusy || !controller.selectedPartIds.length} onClick={controller.previewPlacementRepair}>{uiText('配置と配線をプレビュー', 'Preview placement and routing')}</button>
          {controller.repairBusy ? <button type="button" className="pcb-sync-button" onClick={controller.cancelPlacementRepair}>{uiText('計算を中止', 'Cancel computation')}</button> : null}
          {controller.repairPlan ? <>
            <p>{controller.repairPlan.preview.safe_to_apply ? uiText('検証済みの候補です', 'Candidate ready') : uiText('候補を作成しました（DRCチェックは後で実施できます）', 'Candidate ready (run DRC later to check rules)')}</p>
            {controller.repairPreviewMoves.map(move => <p key={move.refdes}>{move.refdes}: X {((move.x ?? 0) / 10).toFixed(2)} / Y {((move.y ?? 0) / 10).toFixed(2)} mm</p>)}
            <p>{uiText(`追加配線 ${controller.repairPreviewTraces.length} 本`, `Added traces: ${controller.repairPreviewTraces.length}`)}</p>
            <button type="button" className="pcb-sync-button pcb-sync-button-primary" disabled={controller.repairBusy || !controller.repairPlan.preview.candidate_id} onClick={controller.applyPlacementRepair}>{uiText('配置と配線を適用', 'Apply placement and routing')}</button>
          </> : null}
        </div>
        {controller.autoRouteProgress ? (
          <div className="pcb-auto-route-status" role="status" aria-live="polite">
            <div className="pcb-auto-route-status-row pcb-auto-route-status-message">
              <span
                className={`pcb-auto-route-dot ${
                  controller.autoRouteProgress.running
                    ? 'pcb-auto-route-dot-on'
                    : controller.autoRouteProgress.status === 'error'
                      ? 'pcb-auto-route-dot-error'
                      : controller.autoRouteProgress.status === 'done'
                        ? 'pcb-auto-route-dot-done'
                        : 'pcb-auto-route-dot-off'
                }`}
              />
              <span>
                {controller.autoRouteProgress.message === '配線中…'
                  ? uiText('配線中…', 'Routing…')
                  : controller.autoRouteProgress.message === '配線を仕上げ中…'
                    ? uiText('配線を仕上げ中…', 'Optimizing routes…')
                    : controller.autoRouteProgress.message || controller.autoRouteProgress.status}
              </span>
            </div>
            {controller.autoRouteProgress.running ? (
              <>
                <div className="pcb-auto-route-status-row">
                  <span>{uiText('接続', 'Connections')}</span>
                  <span>
                    {uiText(
                      `${controller.autoRouteProgress.routed}/${controller.autoRouteProgress.total_conns} 配線済み · ステップ ${controller.autoRouteProgress.step}/${controller.autoRouteProgress.total_steps}`,
                      `${controller.autoRouteProgress.routed}/${controller.autoRouteProgress.total_conns} routed · Step ${controller.autoRouteProgress.step}/${controller.autoRouteProgress.total_steps}`,
                    )}
                  </span>
                </div>
                {controller.autoRouteProgress.trials > 1 ? (
                  <div className="pcb-auto-route-status-row">
                    <span>{uiText('試行', 'Trials')}</span>
                    <span>
                      {uiText(
                        `${controller.autoRouteProgress.trial}/${controller.autoRouteProgress.trials} パターン比較中`,
                        `${controller.autoRouteProgress.trial}/${controller.autoRouteProgress.trials} comparing patterns`,
                      )}
                    </span>
                  </div>
                ) : null}
                <div className="pcb-auto-route-status-row">
                  <span>{uiText('実行環境', 'Worker')}</span>
                  <span>
                    {controller.autoRouteProgress.threads <= 1
                      ? uiText('ブラウザ計算 (WASM)', 'Browser worker (WASM)')
                      : uiText(`${controller.autoRouteProgress.threads} スレッド (Rayon)`, `${controller.autoRouteProgress.threads} threads (Rayon)`)}
                  </span>
                </div>
                <div className="pcb-auto-route-status-row">
                  <span>{uiText('経過', 'Elapsed')}</span>
                  <span>{(controller.autoRouteProgress.elapsed_ms / 1000).toFixed(1)}s</span>
                </div>
                {controller.autoRouteProgress.current_net ? (
                  <div className="pcb-auto-route-status-row">
                    <span>{uiText('現在', 'Current')}</span>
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
