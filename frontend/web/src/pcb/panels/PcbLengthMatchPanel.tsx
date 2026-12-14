import { useText } from '../../common/language';
import type { usePcbController } from '../usePcbController';

type Controller = ReturnType<typeof usePcbController>;

export function PcbLengthMatchPanel({ controller }: { controller: Controller }) {
  const uiText = useText();
  return (
    <>
      <h4 className="pcb-right-nav-subtitle">{uiText('等長配線 (Length Match)', 'Length Match')}</h4>
      <div className="pcb-length-match">
        <p className="pcb-setting-hint">
          {uiText('短いネットの直線ランにメアンダ（蛇行）を挿入して、グループ内で長さを揃えます。', 'Inserts meanders on straight segments of shorter nets to equalize lengths within the group.')}
        </p>
        <label className="pcb-setting-row" htmlFor="pcb-length-nets">
          <span>Nets</span>
          <input
            id="pcb-length-nets"
            className="pcb-text-input"
            value={controller.lengthMatchNets}
            onChange={(event) => controller.setLengthMatchNets(event.target.value)}
            placeholder="prefix or comma list (e.g. SD_)"
          />
        </label>
        <label className="pcb-setting-row" htmlFor="pcb-length-target">
          <span>Target (mm)</span>
          <input
            id="pcb-length-target"
            className="pcb-text-input"
            value={controller.lengthMatchTarget}
            onChange={(event) => controller.setLengthMatchTarget(event.target.value)}
            placeholder="auto = longest"
          />
        </label>
        <label className="pcb-setting-row" htmlFor="pcb-length-tolerance">
          <span>Tolerance (mm)</span>
          <input
            id="pcb-length-tolerance"
            className="pcb-text-input"
            value={controller.lengthMatchTolerance}
            onChange={(event) => controller.setLengthMatchTolerance(event.target.value)}
          />
        </label>
        <button
          type="button"
          className="pcb-sync-button pcb-sync-button-primary"
          onClick={() => controller.matchLengths()}
          disabled={controller.lengthMatchBusy || controller.diffPairBusy}
        >
          {controller.lengthMatchBusy ? 'Matching…' : 'Run Length Match'}
        </button>
        <button
          type="button"
          className="pcb-sync-button"
          onClick={() => controller.matchLengths(true)}
          disabled={!controller.lengthMatchNets.trim() || controller.lengthMatchBusy || controller.diffPairBusy}
        >
          {uiText('配線長を保って経路を再構成', 'Simplify at fixed lengths')}
        </button>
        <p className="pcb-setting-hint">
          {uiText('Netsで指定した各ネットの長さを保ち、折り返しを減らします。目標長と許容差は使いません。', 'Select nets above to reduce bends while preserving each length. Target and tolerance are ignored.')}
        </p>
        <details>
          <summary>{uiText('高密度基板の一括等長配線', 'Dense group tuning')}</summary>
          <p className="pcb-setting-hint">
            {uiText(
              'グループごとに最長信号に合わせます。指定した信号の配線やビアを移動し、必要に応じて銅箔面の接続を補修します。JSONを選ぶと実行します。',
              'Match each group to its longest signal. This may move signal traces and vias and bridge split pours. Selecting JSON starts tuning.',
            )}
          </p>
          <p className="pcb-setting-hint">
            {uiText('例（各信号の先頭ネットを調整）', 'Example (first net of each signal is tunable)')}
            <code>[[["DQ0"],["DQ1"]],[["CLK","CLK_R"],["CMD"]]]</code>
          </p>
          <input
            aria-label={uiText('一括等長配線のグループJSON', 'Dense tuning groups JSON')}
            type="file" accept=".json,application/json"
            disabled={controller.lengthMatchBusy || controller.diffPairBusy}
            onChange={(event) => {
              const file = event.currentTarget.files?.[0];
              event.currentTarget.value = '';
              if (file) void controller.matchLengths(false, file);
            }}
          />
        </details>
        {controller.lengthMatchBusy ? <button type="button" className="pcb-sync-button" onClick={controller.cancelLengthMatching}>{uiText('計算を中止', 'Cancel computation')}</button> : null}
        {controller.lengthMatchResult ? (
          <div className="pcb-length-match-results">
            <p className="pcb-length-match-summary">
              {uiText(
                `ターゲット ${(controller.lengthMatchResult.target / 10).toFixed(1)}mm · ${controller.lengthMatchResult.nets_matched} nets に +${controller.lengthMatchResult.traces_added} セグメント追加`,
                `Target ${(controller.lengthMatchResult.target / 10).toFixed(1)}mm · ${controller.lengthMatchResult.nets_matched} nets (+${controller.lengthMatchResult.traces_added} segments added)`,
              )}
            </p>
            <ul className="pcb-length-match-list">
              {controller.lengthMatchResult.results
                .filter((r) => r.traces_added > 0)
                .sort((a, b) => (b.after - b.before) - (a.after - a.before))
                .map((r) => (
                  <li key={r.net}>
                    <span className="pcb-net-progress-name">{r.net}</span>
                    <span className="pcb-net-progress-ratio">
                      {(r.before / 10).toFixed(1)}→{(r.after / 10).toFixed(1)}mm
                    </span>
                  </li>
                ))}
            </ul>
          </div>
        ) : null}
      </div>

      <h4 className="pcb-right-nav-subtitle">{uiText('インタラクティブ等長配線 (KiCad風)', 'Interactive Length Tuning (KiCad style)')}</h4>
      <div className="pcb-length-match">
        <p className="pcb-setting-hint">
          {uiText(
            'ターゲット長を指定し、配線の途中（直線セグメント）をクリック→ドラッグでメアンダに変換。マウス移動で振幅を調整し、現在長/目標/差分をライブ表示します。',
            'Set a target length, then click and drag along a straight trace segment to insert meanders. Move the mouse to adjust amplitude with live current/target/delta feedback.',
          )}
        </p>
        <label className="pcb-setting-row" htmlFor="pcb-tune-target">
          <span>{uiText('ターゲット長 (mm)', 'Target length (mm)')}</span>
          <input
            id="pcb-tune-target"
            className="pcb-text-input"
            value={controller.lengthTuneTarget}
            onChange={(event) => controller.setLengthTuneTarget(event.target.value)}
            placeholder="ex: 26"
            title={uiText('この長さに揃える目標値。クリックしたネットが目標未満のときだけメアンダを追加できます', 'Target length to match. Meanders can only be added when the clicked net is shorter than this target')}
          />
        </label>
        <label className="pcb-setting-row" htmlFor="pcb-tune-tolerance">
          <span>Tolerance (mm)</span>
          <input
            id="pcb-tune-tolerance"
            className="pcb-text-input"
            value={controller.lengthTuneTolerance}
            onChange={(event) => controller.setLengthTuneTolerance(event.target.value)}
          />
        </label>
        <p className="pcb-tune-instructions">{uiText('クリック: セグメント選択 · ドラッグ: メアンダ成長 · リリース: 確定', 'Click: select segment · Drag: grow meanders · Release: commit')}</p>
      </div>

      <h4 className="pcb-right-nav-subtitle">{uiText('差動ペア等長配線', 'Differential Pair Length Match')}</h4>
      <div className="pcb-diff-pair">
        <p className="pcb-setting-hint">
          {uiText(
            '各ペアの2本を、長い方の長さに揃えます（短い方にメアンダを挿入）。_P/_N・+/-・P/N サフィックスを自動検出。',
            'Matches both nets of each pair to the longer length by adding meanders to the shorter trace. Auto-detects _P/_N, +/-, and P/N suffixes.',
          )}
        </p>
        <div className="pcb-diff-pair-actions">
          <button type="button" className="pcb-sync-button" onClick={() => controller.detectDiffPairs()}>
            {uiText('ペア検出', 'Detect pairs')}
          </button>
          <button
            type="button"
            className="pcb-sync-button pcb-sync-button-primary"
            onClick={controller.matchDiffPairs}
            disabled={controller.diffPairBusy || controller.lengthMatchBusy || controller.diffPairs.length === 0}
            title={uiText('検出された各ペアを長い方に合わせて等長化します', 'Match each detected pair to the longer trace')}
          >
            {controller.diffPairBusy ? 'Matching…' : `Match Pairs (${controller.diffPairs.length})`}
          </button>
          {controller.diffPairBusy ? <button type="button" className="pcb-sync-button" onClick={controller.cancelLengthMatching}>{uiText('計算を中止', 'Cancel computation')}</button> : null}
        </div>
        <label className="pcb-setting-row" htmlFor="pcb-diff-manual">
          <span>{uiText('手動ペア', 'Manual pairs')}</span>
          <input
            id="pcb-diff-manual"
            className="pcb-text-input"
            value={controller.diffPairManual}
            onChange={(event) => controller.setDiffPairManual(event.target.value)}
            placeholder="ex: USB_D_P,USB_D_N"
            title={uiText('カンマ区切りのネット名。2個ずつが1ペアになります（ペア検出後に反映）', 'Comma-separated net names paired two at a time (applied after pair detection)')}
          />
        </label>
        <div className="pcb-diff-pair-row">
          <label className="pcb-setting-row" htmlFor="pcb-diff-offset">
            <span>{uiText('ペア内差 (mm)', 'Intra-pair offset (mm)')}</span>
            <input
              id="pcb-diff-offset"
              className="pcb-text-input"
              value={controller.diffPairOffset}
              onChange={(event) => controller.setDiffPairOffset(event.target.value)}
              title={uiText('0 なら完全一致。プラス側を短くする場合は正の値を指定', '0 for exact match. Use a positive value to make the + trace shorter')}
            />
          </label>
          <label className="pcb-setting-row" htmlFor="pcb-diff-tolerance">
            <span>Tolerance (mm)</span>
            <input
              id="pcb-diff-tolerance"
              className="pcb-text-input"
              value={controller.diffPairTolerance}
              onChange={(event) => controller.setDiffPairTolerance(event.target.value)}
            />
          </label>
        </div>
        {controller.diffPairs.length > 0 ? (
          <ul className="pcb-diff-pair-list">
            {controller.diffPairs.map((pair) => {
              const delta = Math.abs(pair.lenPlus - pair.lenMinus);
              return (
                <li key={`${pair.base}-${pair.plus}-${pair.minus}`} className="pcb-diff-pair-item">
                  <span className="pcb-diff-pair-name">{pair.base}</span>
                  <span className="pcb-diff-pair-nets">
                    <span className="pcb-diff-pair-badge pcb-diff-pair-plus">+</span> {pair.plus} {pair.lenPlus > 0 ? `${(pair.lenPlus / 10).toFixed(1)}mm` : '—'}
                    <span className="pcb-diff-pair-badge pcb-diff-pair-minus">−</span> {pair.minus} {pair.lenMinus > 0 ? `${(pair.lenMinus / 10).toFixed(1)}mm` : '—'}
                  </span>
                  <span className="pcb-diff-pair-delta">Δ {(delta / 10).toFixed(1)}mm</span>
                </li>
              );
            })}
          </ul>
        ) : (
          <p className="pcb-diff-pair-empty">{uiText('ペア未検出。ペア検出を押すか、手動でネット名を指定してください。', 'No pairs detected. Click Detect pairs or specify manual net names.')}</p>
        )}
        {controller.diffPairResult ? (
          <div className="pcb-length-match-results">
            <p className="pcb-length-match-summary">
              {uiText(
                `${controller.diffPairResult.length} ペア処理 · 合計 +${controller.diffPairResult.reduce((s, r) => s + r.tracesAdded, 0)} セグメント`,
                `${controller.diffPairResult.length} pairs processed · total +${controller.diffPairResult.reduce((s, r) => s + r.tracesAdded, 0)} segments`,
              )}
            </p>
            <ul className="pcb-length-match-list">
              {controller.diffPairResult
                .filter((r) => r.tracesAdded > 0)
                .map((r) => (
                  <li key={r.base}>
                    <span className="pcb-net-progress-name">{r.base}</span>
                    <span className="pcb-net-progress-ratio">
                      {r.plus} {(r.beforePlus / 10).toFixed(1)}→{(r.afterPlus / 10).toFixed(1)}mm ·{' '}
                      {r.minus} {(r.beforeMinus / 10).toFixed(1)}→{(r.afterMinus / 10).toFixed(1)}mm
                    </span>
                  </li>
                ))}
            </ul>
          </div>
        ) : null}
      </div>
    </>
  );
}
