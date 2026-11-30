import { useEffect, useRef, useState } from 'react';
import type { DrcIssue } from './types';

type Counts = { danger: number; warning: number; good: number };
type Measurement = { band: 'danger' | 'warning' | 'good'; value_mm: number | null; layer: string; object_a: string; object_b: string | null; location: DrcIssue['location'] };
type Category = {
  id: string; group: string; label: string; coverage: 'partial' | 'unavailable' | 'model_invariant'; note: string;
  ranges: { danger_below_mm: number; warning_below_mm: number; observed_mil: [number, number, number] | null; thresholds_inclusive?: boolean } | null;
  search_radius_mm: number | null; search_radius_inclusive?: boolean; total: Counts | null; displayed: Counts | null;
  layers: Array<{ layer: string; measured_count: number; total: Counts; displayed: Counts; truncated: boolean; samples: Measurement[]; display_cutoff_tie?: { band: Measurement['band']; value_mm: number; eligible_count: number; shown_count: number; omitted_count: number; candidates: Measurement[]; candidates_truncated: boolean } }>;
};
type ReferenceSample = { value_mm: number; object_a: string; object_b: string; source_kind: string; mapped_pad: string | null; layer: string; location: DrcIssue['location'] };
type ReferenceCheck = { id: string; label: string; classification: string; criterion_mm: number; affects_fabrication_gate: boolean; automatic_reroute_required: boolean; total_candidates: number; minimum_gap_mm: number | null; note: string; layers: Array<{ layer: string; measured_count: number; truncated: boolean; samples: ReferenceSample[] }> };
type MaskScope = { single_aperture_windows: number; region_windows: number; compound_pad_groups: number; overlapping_aperture_windows_unverified: number; compared_aperture_windows: number; unclassified_aperture_windows?: number; unclassified_round_copper_pairs?: number; unresolved_mask_objects: number; region_recognition: string; external_object_match_verified: boolean };
type Report = { profile: string; input_sha256: string; notes: string[]; sample_limit_per_layer: number; dedicated_mask_graphics: number; categories: Category[]; mask_comparison_scope?: MaskScope; reference_checks?: ReferenceCheck[] };
const count = (c: Counts | null) => c ? c.danger + c.warning + c.good : 0;
const groupNames: Record<string, string> = { routing: '配線・ランド', mask: 'レジスト', silk: 'シルク', drill: 'ドリル' };
const bandLabels = { danger: 'Danger', warning: 'Warning', good: 'Good' };

export function PcbJlcDfmComparison({ projectId, onSelectIssue }: { projectId: string; onSelectIssue: (issue: DrcIssue) => void }) {
  const [report, setReport] = useState<Report | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [run, setRun] = useState(0);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const detailRef = useRef<HTMLElement>(null);
  useEffect(() => { detailRef.current?.scrollIntoView({ block: 'nearest' }); }, [selectedId]);
  useEffect(() => {
    const controller = new AbortController();
    setLoading(true); setError(null); setReport(null); setSelectedId(null);
    void fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/board/dfm-comparison`, { signal: controller.signal })
      .then(async (r) => { if (!r.ok) throw new Error(`HTTP ${r.status}`); return await r.json() as Report; })
      .then((r) => { if (!controller.signal.aborted) setReport(r); })
      .catch((e: Error) => { if (!controller.signal.aborted) setError(e.message); })
      .finally(() => { if (!controller.signal.aborted) setLoading(false); });
    return () => controller.abort();
  }, [projectId, run]);
  const selected = report?.categories.find((c) => c.id === selectedId);
  return <div className="pcb-jlc-comparison">
    <div className="pcb-jlc-intro">
      <strong>JLCDFM比較（近似）</strong>
      <p>観察した閾値による近似比較です。形状認識はJLCDFMと完全には一致しません。製造の可否とPOFV工程確認は「製造判定」で確認してください。</p>
      <button type="button" className="pcb-sync-button" disabled={loading} onClick={() => setRun((n) => n + 1)}>{loading ? '比較中…' : '比較を再実行'}</button>
    </div>
    {error ? <p role="alert">比較を取得できませんでした: {error}</p> : null}
    {report ? <>
      <p className="pcb-jlc-note">項目・層ごとに低い値から最大{report.sample_limit_per_layer}件を表示。計測総数も保持します。未対応項目と検索範囲外を合格扱いにはしません。</p>
      {report.mask_comparison_scope ? <details className="pcb-jlc-notes pcb-jlc-recognition">
        <summary>開口の対象認識：合成・任意図形は未検証</summary>
        <p>単体開口{report.mask_comparison_scope.single_aperture_windows}個、合成・任意図形{report.mask_comparison_scope.region_windows}個。重なりにより独立した境界として扱わない開口{report.mask_comparison_scope.overlapping_aperture_windows_unverified}個。</p>
        <p>「開口対隣接配線」は単体開口{report.mask_comparison_scope.compared_aperture_windows}個を対象にします。対象外の形状は下の参考距離へ分け、合格や修正必須とは判定しません。</p>
        {report.mask_comparison_scope.unclassified_aperture_windows ? <p>対象認識外の単体開口：{report.mask_comparison_scope.unclassified_aperture_windows}個（合格とは判定しません）。</p> : null}
        {report.mask_comparison_scope.unclassified_round_copper_pairs ? <p>開口の角付近と丸銅箔の認識対象外：{report.mask_comparison_scope.unclassified_round_copper_pairs}組（認識境界は近似です。合格とは判定しません）。</p> : null}
        {report.mask_comparison_scope.unresolved_mask_objects ? <p>解決できないマスク図形：{report.mask_comparison_scope.unresolved_mask_objects}個</p> : null}
      </details> : null}
      <table className="pcb-jlc-table"><thead><tr><th scope="col">検査項目</th><th scope="col">Danger</th><th scope="col">Warning</th><th scope="col">Good</th><th scope="col">計測総数</th></tr></thead>
        <tbody>{Object.entries(groupNames).map(([group, label]) => <Group key={group} group={group} label={label} categories={report.categories} selected={selectedId} onSelect={setSelectedId} />)}</tbody>
      </table>
      {selected ? <section ref={detailRef} className="pcb-jlc-detail" aria-label={`${selected.label}の詳細`}>
        <h4>{selected.label}</h4><p>{selected.note}</p>
        {selected.ranges ? <p>Danger: {selected.ranges.danger_below_mm.toFixed(4)} mm{selected.ranges.thresholds_inclusive ? '以下' : '未満'} ／ Warning: Dangerを除く{selected.ranges.warning_below_mm.toFixed(4)} mm{selected.ranges.thresholds_inclusive ? '以下' : '未満'} ／ Good: {selected.ranges.thresholds_inclusive ? 'それより大きい値' : 'それ以上'}</p> : null}
        {selected.search_radius_mm !== null ? <p>比較の近傍検索範囲: {selected.search_radius_mm} mm{selected.search_radius_inclusive === false ? '未満' : '以内'}</p> : null}
        {selected.layers.map((layer) => <div key={layer.layer}>
          <h5>{layer.layer} — 表示{count(layer.displayed)} / 計測{layer.measured_count}{layer.truncated ? '（表示を省略）' : ''}</h5>
          {layer.display_cutoff_tie ? <details className="pcb-jlc-notes">
            <summary>表示上限の同値候補：{layer.display_cutoff_tie.eligible_count}件から{layer.display_cutoff_tie.shown_count}件を表示</summary>
            <p>上限位置の{bandLabels[layer.display_cutoff_tie.band]} {layer.display_cutoff_tie.value_mm.toFixed(6)} mmに、未表示{layer.display_cutoff_tie.omitted_count}件があります。判定と距離は維持し、省略候補も確認できます。JLCDFMの表示順との一致は保証しません。</p>
            {layer.display_cutoff_tie.candidates.map((m, i) => <button type="button" key={`cutoff-${m.object_a}-${i}`} className={`pcb-drc-item pcb-jlc-point pcb-jlc-${m.band}`}
              onClick={() => onSelectIssue({ code: 'JLCDFM_COMPARISON', severity: 'info', message: selected.label, location: m.location })}>
              <span>{bandLabels[m.band]} {m.value_mm?.toFixed(6)} mm</span><span>{m.object_a}{m.object_b ? ` ↔ ${m.object_b}` : ''}</span>
            </button>)}
            {layer.display_cutoff_tie.candidates_truncated ? <p>同値候補一覧も最大{report.sample_limit_per_layer}件まで表示しています。</p> : null}
          </details> : null}
          {layer.samples.map((m, i) => <button type="button" key={`${m.object_a}-${i}`} className={`pcb-drc-item pcb-jlc-point pcb-jlc-${m.band}`}
            onClick={() => onSelectIssue({ code: 'JLCDFM_COMPARISON', severity: 'info', message: selected.label, location: m.location })}>
            <span>{bandLabels[m.band]} {m.value_mm === null ? '形状の確認' : `${m.value_mm.toFixed(4)} mm`}</span>
            <span>{m.object_a}{m.object_b ? ` ↔ ${m.object_b}` : ''}</span>
          </button>)}
        </div>)}
        {selected.layers.length === 0 ? <p>{selected.coverage === 'unavailable' ? '対象認識は未対応です。合格0件とは異なります。' : 'この計測範囲に表示対象はありません。'}</p> : null}
      </section> : null}
      {report.reference_checks?.map((check) => <details key={check.id} className="pcb-jlc-reference">
        <summary>{check.label}：{check.total_candidates}組（参考）</summary>
        <p>{check.note}</p>
        <p>距離基準{check.criterion_mm.toFixed(4)} mm未満の幾何候補。{check.minimum_gap_mm === null ? 'この範囲に候補はありません。対象認識の合格を意味しません。' : `最小${check.minimum_gap_mm.toFixed(5)} mm。`}</p>
        <p>Danger／Warning／Goodと製造ブロックには加算せず、自動再配線も要求しません。単位は出力領域×元の配線区間です。</p>
        {check.layers.map((layer) => <div key={layer.layer}><h5>{layer.layer} — 表示{layer.samples.length} / 候補{layer.measured_count}{layer.truncated ? '（表示を省略）' : ''}</h5>
          {layer.samples.map((m, i) => <button key={`${m.object_a}-${m.object_b}-${i}`} type="button" className="pcb-drc-item pcb-jlc-point"
            onClick={() => onSelectIssue({ code: 'MASK_GEOMETRY_REFERENCE', severity: 'info', message: check.label, location: m.location })}>
            <span>参考距離 {m.value_mm.toFixed(5)} mm{m.mapped_pad ? ` / ${m.mapped_pad}` : ''}</span>
            <span>{m.object_a} ↔ {m.object_b}</span>
          </button>)}
        </div>)}
      </details>)}
      <details className="pcb-jlc-notes"><summary>比較範囲と制限</summary><ul>{report.notes.map((n) => <li key={n}>{n}</li>)}</ul>
        <p>専用マスク図形: {report.dedicated_mask_graphics}個。対応を確認できない形状は参考距離として区別します。</p>
        <p>入力識別子: {report.input_sha256.slice(0, 16)}</p>
      </details>
    </> : null}
  </div>;
}
function Group({ group, label, categories, selected, onSelect }: { group: string; label: string; categories: Category[]; selected: string | null; onSelect: (id: string) => void }) {
  return <><tr><th colSpan={5} scope="rowgroup" className="pcb-jlc-group">{label}</th></tr>
    {categories.filter((c) => c.group === group).map((c) => <tr key={c.id} className={selected === c.id ? 'pcb-jlc-selected' : ''}>
      <th scope="row"><button type="button" title={c.note} aria-pressed={selected === c.id} onClick={() => onSelect(c.id)}>{c.label}</button>
        <small>{c.coverage === 'unavailable' ? '未対応' : c.coverage === 'model_invariant' ? '生成規則を確認' : '一部対象'}</small></th>
      {(['danger', 'warning', 'good'] as const).map((band) => <td key={band} className={`pcb-jlc-${band}`}>{c.displayed ? c.displayed[band] : '—'}</td>)}
      <td>{c.total ? count(c.total) : '—'}</td>
    </tr>)}
  </>;
}
