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
          title={uiText('ui.keep_already_routed_nets_intact_and_route')}
        >
          <input
            id="pcb-auto-route-unrouted-only"
            type="checkbox"
            checked={controller.autoRouteUnroutedOnly}
            onChange={(event) => controller.setAutoRouteUnroutedOnly(event.target.checked)}
          />
          <span>{uiText('ui.route_unrouted_nets_only')}</span>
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
          <span>{uiText('ui.routing_attempts')}</span>
          <input
            id="pcb-auto-route-trials"
            className="pcb-setting-input"
            type="number"
            min="1"
            max="8"
            step="1"
            value={controller.autoRouteTrials}
            disabled={!controller.autoRouteOptimize}
            title={uiText('ui.tries_connection_orders_in_parallel_and_picks')}
            onChange={(event) =>
              controller.setAutoRouteTrials(Math.min(8, Math.max(1, Number(event.target.value) || 4)))
            }
          />
        </label>
        <div className="pcb-length-target">
          <label className="pcb-setting-row" htmlFor="pcb-route-length-target">
            <span>{uiText('ui.target_length_mm')}</span>
            <input
              id="pcb-route-length-target"
              className="pcb-text-input"
              value={controller.lengthTarget}
              onChange={(event) => controller.setLengthTarget(event.target.value)}
              placeholder={labelText('emptyShortest')}
              title={uiText('ui.when_set_routes_target_nets_to_match')}
            />
          </label>
          <label className="pcb-setting-row" htmlFor="pcb-route-length-nets">
            <span>{uiText('ui.target_nets')}</span>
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
            ? uiText('ui.routing')
            : `Run Auto-Route${controller.ratsnestConnectionCount > 0 ? ` (${controller.ratsnestConnectionCount})` : ''}`}
        </button>
        {controller.autoRouteRunning ? <button type="button" className="pcb-sync-button" onClick={controller.cancelAutoRoute}>{uiText('ui.cancel_computation')}</button> : null}
        <button
          type="button"
          className="pcb-sync-button"
          disabled={controller.autoRouteRunning || controller.unconnectedCopperCount === 0}
          title={uiText('ui.remove_dangling_traces_and_isolated_vias_not')}
          onClick={controller.cleanupUnconnectedCopper}
        >
          {uiText('ui.clean_up_unconnected_traces_0_2', controller.unconnectedCopperCount)}
        </button>
        <div className="pcb-setting-group">
          <h4>{uiText('ui.move_and_reroute_selected_parts')}</h4>
          <label className="pcb-setting-row"><span>{uiText('ui.target_2')}</span><select aria-label={uiText('ui.reroute_after_move')} value={controller.repairMode} onChange={e => controller.setRepairMode(e.target.value as 'move_repair' | 'placement_route')}>
            <option value="move_repair">{uiText('ui.nets_on_moved_parts')}</option><option value="placement_route">{uiText('ui.entire_board')}</option>
          </select></label>
          <label className="pcb-setting-row"><span>{uiText('ui.move_x_mm')}</span><input aria-label={uiText('ui.move_x_mm')} className="pcb-setting-input" type="number" step="0.1" value={controller.repairDx} onChange={e => controller.setRepairDx(e.target.value)} /></label>
          <label className="pcb-setting-row"><span>{uiText('ui.move_y_mm')}</span><input aria-label={uiText('ui.move_y_mm')} className="pcb-setting-input" type="number" step="0.1" value={controller.repairDy} onChange={e => controller.setRepairDy(e.target.value)} /></label>
          <button type="button" className="pcb-sync-button" disabled={controller.repairBusy || !controller.selectedPartIds.length} onClick={controller.previewPlacementRepair}>{uiText('ui.preview_placement_and_routing')}</button>
          {controller.repairBusy ? <button type="button" className="pcb-sync-button" onClick={controller.cancelPlacementRepair}>{uiText('ui.cancel_computation')}</button> : null}
          {controller.repairPlan ? <>
            <p>{controller.repairPlan.preview.safe_to_apply ? uiText('ui.candidate_ready') : uiText('ui.candidate_ready_run_drc_later_to_check')}</p>
            {controller.repairPreviewMoves.map(move => <p key={move.refdes}>{move.refdes}: X {((move.x ?? 0) / 10).toFixed(2)} / Y {((move.y ?? 0) / 10).toFixed(2)} mm</p>)}
            <p>{uiText('ui.added_traces_0', controller.repairPreviewTraces.length)}</p>
            <button type="button" className="pcb-sync-button pcb-sync-button-primary" disabled={controller.repairBusy || !controller.repairPlan.preview.candidate_id} onClick={controller.applyPlacementRepair}>{uiText('ui.apply_placement_and_routing')}</button>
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
                  ? uiText('ui.routing')
                  : controller.autoRouteProgress.message === '配線を仕上げ中…'
                    ? uiText('ui.optimizing_routes')
                    : controller.autoRouteProgress.message || controller.autoRouteProgress.status}
              </span>
            </div>
            {controller.autoRouteProgress.running ? (
              <>
                <div className="pcb-auto-route-status-row">
                  <span>{uiText('ui.connections')}</span>
                  <span>
                    {uiText('ui.0_1_routed_step_2_3', controller.autoRouteProgress.routed, controller.autoRouteProgress.total_conns, controller.autoRouteProgress.step, controller.autoRouteProgress.total_steps)}
                  </span>
                </div>
                {controller.autoRouteProgress.trials > 1 ? (
                  <div className="pcb-auto-route-status-row">
                    <span>{uiText('ui.trials')}</span>
                    <span>
                      {uiText('ui.0_1_comparing_patterns', controller.autoRouteProgress.trial, controller.autoRouteProgress.trials)}
                    </span>
                  </div>
                ) : null}
                <div className="pcb-auto-route-status-row">
                  <span>{uiText('ui.worker')}</span>
                  <span>
                    {controller.autoRouteProgress.threads <= 1
                      ? uiText('ui.browser_worker_wasm')
                      : uiText('ui.0_threads_rayon', controller.autoRouteProgress.threads)}
                  </span>
                </div>
                <div className="pcb-auto-route-status-row">
                  <span>{uiText('ui.elapsed')}</span>
                  <span>{(controller.autoRouteProgress.elapsed_ms / 1000).toFixed(1)}s</span>
                </div>
                {controller.autoRouteProgress.current_net ? (
                  <div className="pcb-auto-route-status-row">
                    <span>{uiText('ui.current')}</span>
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
