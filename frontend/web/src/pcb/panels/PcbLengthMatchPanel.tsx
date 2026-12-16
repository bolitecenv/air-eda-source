import { useLabel } from '../../common/labels';
import { useText } from '../../common/language';
import type { usePcbController } from '../usePcbController';

type Controller = ReturnType<typeof usePcbController>;

export function PcbLengthMatchPanel({ controller }: { controller: Controller }) {
  const labelText = useLabel();
  const uiText = useText();
  const { meander, setMeander } = controller;
  const pitch = Number(meander.spacing_mm);
  const radius = pitch * Number(meander.radius_percent) / 200;
  const height = Number(meander.max_amplitude_mm);
  const valid = radius > 0 && radius <= pitch / 2 && height >= 2 * radius && Number(meander.min_amplitude_mm) > 0 && Number(meander.min_amplitude_mm) <= height;
  const span = 2 * pitch + 2 * radius;
  const arc = (x: number, y: number, turn: number) => `a${radius} ${radius} 0 0 ${turn} ${x} ${y}`;
  const leg = height - 2 * radius;
  const flat = pitch - 2 * radius;
  const cap = (sign: number, turn: number) => `${arc(radius, sign * radius, turn)} h${flat} ${arc(radius, -sign * radius, turn)}`;
  return (
    <>
      <h4 className="pcb-right-nav-subtitle">{uiText('ミアンダ配線', 'Meander tuning')}</h4>
      <div className="pcb-length-match">
        <p className="pcb-setting-hint">
          {uiText(
            '直線やベジェ配線をクリックし、配線に沿ってドラッグした区間だけを蛇行させます。配線から離す距離で振幅を調整します。',
            'Drag along a straight or curved track to choose the span. Drag across it to adjust amplitude.',
          )}
        </p>
        <label className="pcb-setting-row" htmlFor="pcb-tune-target">
          <span>{uiText('ターゲット長 (mm)', 'Target length (mm)')}</span>
          <input
            id="pcb-tune-target"
            className="pcb-text-input"
            value={controller.lengthTuneTarget}
            onChange={(event) => controller.setLengthTuneTarget(event.target.value)}
            placeholder={uiText('空欄で自由調整','Blank for free tuning')}
            title={uiText('ネット全長、ネット未指定なら選択した線の長さ', 'Target net length or selected line length if unassigned')}
          />
        </label>
        <label className="pcb-setting-row" htmlFor="pcb-tune-tolerance">
          <span>{labelText('toleranceMm')}</span>
          <input
            id="pcb-tune-tolerance"
            className="pcb-text-input"
            value={controller.lengthTuneTolerance}
            onChange={(event) => controller.setLengthTuneTolerance(event.target.value)}
          />
        </label>
        <strong>{uiText('ミアンダ形状', 'Meander geometry')}</strong>
        {valid && (
          <svg role="img" aria-label={uiText('円弧折り返しの寸法例', 'Rounded meander dimensions')}
            width="100%" height="112" viewBox={`${-pitch} ${-height * 1.22} ${span + 2 * pitch} ${height * 2.44}`}>
            <path d={`M${-pitch} 0 H${span + pitch}`} stroke="currentColor" opacity=".35" strokeDasharray="4 4" vectorEffect="non-scaling-stroke" />
            <path d={`M${-pitch} 0 H0 ${arc(radius, radius, 1)} v${leg} ${cap(1, 0)}
              v${-2 * (height - radius)} ${cap(-1, 1)} v${leg} ${arc(radius, radius, 0)} h${pitch}`}
              fill="none" stroke="#e57551" strokeWidth="5" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
          </svg>
        )}
        {([
          ['min_amplitude_mm', uiText('最小振幅 (mm)', 'Min amplitude (mm)')],
          ['max_amplitude_mm', uiText('最大振幅 (mm)', 'Max amplitude (mm)')],
          ['spacing_mm', uiText('中心間隔 (mm)', 'Pitch (mm)')],
          ['radius_percent', uiText('折り返し半径 (%)', 'Bend radius (%)')],
        ] as const).map(([key, label]) => (
          <label className="pcb-setting-row" key={key}>
            <span>{label}</span>
            <input className="pcb-text-input" type="number" min={key === 'radius_percent' ? 1 : 0.01}
              max={key === 'radius_percent' ? 100 : undefined} step={key === 'radius_percent' ? 1 : 0.01}
              value={meander[key]} onChange={event => setMeander({ ...meander, [key]: event.target.value })} />
          </label>
        ))}
        <p className="pcb-setting-hint">{valid
          ? uiText(`半径 ${radius.toFixed(3)} mm。100% で半円。ドラッグした側から交互に折り返します。`, `Radius ${radius.toFixed(3)} mm. 100% gives semicircles. Drag to choose the first side.`)
          : uiText('振幅と半径を確認してください。最大振幅は直径以上に設定します。', 'Check amplitude and radius. Maximum amplitude must cover the bend diameter.')}</p>
        {controller.tunePreview && controller.tunePreview.teeth > 0 && (
          <output className="pcb-setting-hint">
            {uiText('選択区間', 'Selected span')} {(controller.tunePreview.runLen / 10).toFixed(2)} mm → {(controller.tunePreview.fullLen / 10).toFixed(2)} mm<br />
            {uiText('折り返し', 'Turns')} {controller.tunePreview.teeth} · {uiText('振幅', 'Amplitude')} {(controller.tunePreview.amplitude / 10).toFixed(3)} mm
          </output>
        )}
        {controller.tunePreview?.teeth === 0 && (
          <output className="pcb-setting-hint">
            {uiText('黄色の点の間に折り返しが入りません。配線に沿って範囲を広げるか、間隔・目標長を調整してください。', 'No turn fits between the yellow markers. Extend the span or adjust the spacing or target.')}
          </output>
        )}
        <p className="pcb-tune-instructions">{uiText('マウスを離して確定 · Esc で中止', 'Release to commit · Esc to cancel')}</p>
      </div>

      <h4 className="pcb-right-nav-subtitle">{uiText('等長配線 (Length Match)', 'Length Match')}</h4>
      <div className="pcb-length-match">
        <p className="pcb-setting-hint">
          {uiText('短いネットの直線ランにミアンダ（蛇行）を挿入して、グループ内で長さを揃えます。', 'Inserts meanders on straight segments of shorter nets to equalize lengths within the group.')}
        </p>
        <label className="pcb-setting-row" htmlFor="pcb-length-nets">
          <span>{labelText('nets')}</span>
          <input
            id="pcb-length-nets"
            className="pcb-text-input"
            value={controller.lengthMatchNets}
            onChange={(event) => controller.setLengthMatchNets(event.target.value)}
            placeholder={labelText('prefixOrCommaListE')}
          />
        </label>
        <label className="pcb-setting-row" htmlFor="pcb-length-target">
          <span>{labelText('targetMm')}</span>
          <input
            id="pcb-length-target"
            className="pcb-text-input"
            value={controller.lengthMatchTarget}
            onChange={(event) => controller.setLengthMatchTarget(event.target.value)}
            placeholder={labelText('autoLongest')}
          />
        </label>
        <label className="pcb-setting-row" htmlFor="pcb-length-tolerance">
          <span>{labelText('toleranceMm')}</span>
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
        <button
          type="button"
          className="pcb-sync-button"
          onClick={() => controller.matchLengths("bezier")}
          disabled={!controller.lengthMatchNets.trim() || controller.lengthMatchBusy || controller.diffPairBusy}
        >
          {uiText('ミアンダの両側をベジェ曲線で再配線', 'Route meander approaches with Bézier curves')}
        </button>
        <p className="pcb-setting-hint">
          {uiText('半円ミアンダを含む分岐のない単一層の配線が対象です。配線長と端点を保ち、必要に応じて振幅や折り返し数を調整します。', 'For unbranched single-layer traces with semicircular tuning. Preserves length and endpoints by adjusting amplitude or turn count.')}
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

      <h4 className="pcb-right-nav-subtitle">{uiText('差動ペア等長配線', 'Differential Pair Length Match')}</h4>
      <div className="pcb-diff-pair">
        <p className="pcb-setting-hint">
          {uiText(
            '各ペアの2本を、長い方の長さに揃えます（短い方にミアンダを挿入）。_P/_N・+/-・P/N サフィックスを自動検出。',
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
            placeholder={labelText('exUSBDPUSB')}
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
            <span>{labelText('toleranceMm')}</span>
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
