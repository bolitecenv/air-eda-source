import { useLabel } from '../common/labels';
import { useEffect, useMemo, useRef, useState } from 'react';
import { useLanguage, useText, type Language } from '../common/language';
import { HelpTip } from './HelpTip';
import {
  jlcDfmGroups,
  localizeDfmCategory,
  localizeDfmReferenceCheck,
  localizeDfmReportNote,
} from './jlcDfmI18n';
import type { DrcIssue } from './types';

type Band = 'danger' | 'warning' | 'good';
type Counts = { danger: number; warning: number; good: number };
type Measurement = {
  band: Band;
  value_mm: number | null;
  layer: string;
  object_a: string;
  object_b: string | null;
  location: DrcIssue['location'];
};
type CategoryLayer = {
  layer: string;
  measured_count: number;
  total: Counts;
  displayed: Counts;
  truncated: boolean;
  samples: Measurement[];
  display_cutoff_tie?: {
    band: Band;
    value_mm: number;
    eligible_count: number;
    shown_count: number;
    omitted_count: number;
    candidates: Measurement[];
    candidates_truncated: boolean;
  };
};
type Category = {
  id: string;
  group: string;
  label: string;
  coverage: 'partial' | 'unavailable' | 'model_invariant';
  note: string;
  ranges: {
    danger_below_mm: number;
    warning_below_mm: number;
    observed_mil: [number, number, number] | null;
    thresholds_inclusive?: boolean;
  } | null;
  search_radius_mm: number | null;
  search_radius_inclusive?: boolean;
  total: Counts | null;
  displayed: Counts | null;
  layers: CategoryLayer[];
};
type ReferenceSample = {
  value_mm: number;
  object_a: string;
  object_b: string;
  source_kind: string;
  mapped_pad: string | null;
  layer: string;
  location: DrcIssue['location'];
};
type ReferenceCheck = {
  id: string;
  label: string;
  classification: string;
  criterion_mm: number;
  affects_fabrication_gate: boolean;
  automatic_reroute_required: boolean;
  total_candidates: number;
  minimum_gap_mm: number | null;
  note: string;
  layers: Array<{ layer: string; measured_count: number; truncated: boolean; samples: ReferenceSample[] }>;
};
type MaskScope = {
  single_aperture_windows: number;
  region_windows: number;
  compound_pad_groups: number;
  overlapping_aperture_windows_unverified: number;
  compared_aperture_windows: number;
  unclassified_aperture_windows?: number;
  unclassified_round_copper_pairs?: number;
  unresolved_mask_objects: number;
  region_recognition: string;
  external_object_match_verified: boolean;
};
type Report = {
  profile: string;
  input_sha256: string;
  notes: string[];
  sample_limit_per_layer: number;
  dedicated_mask_graphics: number;
  categories: Category[];
  mask_comparison_scope?: MaskScope;
  reference_checks?: ReferenceCheck[];
};

const count = (c: Counts | null) => (c ? c.danger + c.warning + c.good : 0);
const bandLabels: Record<Band, string> = { danger: 'Danger', warning: 'Warning', good: 'Good' };
const bandSeverity: Record<Band, DrcIssue['severity']> = { danger: 'error', warning: 'warning', good: 'info' };

function layerShortName(layer: string): string {
  switch (layer) {
    case 'front_copper': return 'F.Cu';
    case 'back_copper': return 'B.Cu';
    case 'silkscreen':
    case 'front_silkscreen': return 'F.SilkS';
    case 'silkscreen_back':
    case 'back_silkscreen': return 'B.SilkS';
    case 'solder_mask':
    case 'front_solder_mask': return 'F.Mask';
    case 'solder_mask_back':
    case 'back_solder_mask': return 'B.Mask';
    case 'board_outline': return 'Edge.Cuts';
    default: return layer.replace(/^in(\d+)_copper$/, 'In$1.Cu');
  }
}

function formatMmMil(mm: number | null, language: Language): { mm: string; mil: string | null } {
  if (mm === null) return { mm: language === 'en' ? 'Inspect shape' : '形状確認', mil: null };
  const mil = mm / 0.0254;
  return { mm: `${mm.toFixed(3)} mm`, mil: `${mil.toFixed(2)} mil` };
}

function categoryStatus(c: Category): 'danger' | 'warning' | 'good' | 'empty' | 'unavailable' {
  if (c.coverage === 'unavailable') return 'unavailable';
  const totals = c.total ?? c.displayed;
  if (!totals || count(totals) === 0) return 'empty';
  if (totals.danger > 0) return 'danger';
  if (totals.warning > 0) return 'warning';
  return 'good';
}

export function PcbJlcDfmComparison({ projectId, onSelectIssue }: { projectId: string; onSelectIssue: (issue: DrcIssue) => void }) {
  const labelText = useLabel();
  const language = useLanguage();
  const uiText = useText();
  const [report, setReport] = useState<Report | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [run, setRun] = useState(0);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [bandFilter, setBandFilter] = useState<'all' | 'issues' | Band>('all');
  const [hideUnavailable, setHideUnavailable] = useState(true);
  const [collapsedGroups, setCollapsedGroups] = useState<Set<string>>(() => new Set());
  const [activeLayerTab, setActiveLayerTab] = useState<string>('all');
  const [activePointKey, setActivePointKey] = useState<string | null>(null);
  const detailRef = useRef<HTMLElement>(null);

  const userSelectedRef = useRef(false);

  useEffect(() => {
    setActiveLayerTab('all');
    setActivePointKey(null);
    if (selectedId && userSelectedRef.current) {
      detailRef.current?.scrollIntoView({ block: 'nearest' });
    }
    userSelectedRef.current = false;
  }, [selectedId]);

  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    setError(null);
    setReport(null);
    setSelectedId(null);
    void fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/board/dfm-comparison`, { signal: controller.signal })
      .then(async (r) => { if (!r.ok) throw new Error(`HTTP ${r.status}`); return await r.json() as Report; })
      .then((r) => {
        if (controller.signal.aborted) return;
        setReport(r);
        // Auto-select the highest-priority actionable category (Danger -> Warning -> first measured)
        const firstDanger = r.categories.find((c) => (c.total?.danger ?? c.displayed?.danger ?? 0) > 0);
        const firstWarning = r.categories.find((c) => (c.total?.warning ?? c.displayed?.warning ?? 0) > 0);
        const firstMeasured = r.categories.find((c) => count(c.total ?? c.displayed) > 0);
        setSelectedId((firstDanger ?? firstWarning ?? firstMeasured)?.id ?? null);
      })
      .catch((e: Error) => { if (!controller.signal.aborted) setError(e.message); })
      .finally(() => { if (!controller.signal.aborted) setLoading(false); });
    return () => controller.abort();
  }, [projectId, run]);

  const summary = useMemo(() => {
    const totals: Counts = { danger: 0, warning: 0, good: 0 };
    let dangerCats = 0;
    let warningCats = 0;
    let goodCats = 0;
    let unavailableCats = 0;
    for (const c of report?.categories ?? []) {
      const st = categoryStatus(c);
      if (st === 'unavailable') { unavailableCats += 1; continue; }
      const src = c.total ?? c.displayed;
      if (src) {
        totals.danger += src.danger;
        totals.warning += src.warning;
        totals.good += src.good;
      }
      if (st === 'danger') dangerCats += 1;
      else if (st === 'warning') warningCats += 1;
      else if (st === 'good') goodCats += 1;
    }
    return { totals, dangerCats, warningCats, goodCats, unavailableCats };
  }, [report]);

  const groupOrder = useMemo(() => jlcDfmGroups(language), [language]);

  const localizedCategories = useMemo(
    () => (report?.categories ?? []).map((c) => localizeDfmCategory(c, language)),
    [report, language],
  );

  const filteredCategories = useMemo(() => {
    return localizedCategories.filter((c) => {
      if (hideUnavailable && c.coverage === 'unavailable') return false;
      if (bandFilter === 'all') return true;
      const src = c.total ?? c.displayed;
      if (!src) return false;
      if (bandFilter === 'issues') return src.danger > 0 || src.warning > 0;
      return src[bandFilter] > 0;
    });
  }, [localizedCategories, bandFilter, hideUnavailable]);

  const selected = localizedCategories.find((c) => c.id === selectedId) ?? null;

  const selectedSamples = useMemo(() => {
    if (!selected) return [];
    const layers = activeLayerTab === 'all'
      ? selected.layers
      : selected.layers.filter((l) => l.layer === activeLayerTab);
    return layers.flatMap((layer) =>
      layer.samples
        .filter((m) => {
          if (bandFilter === 'all') return true;
          if (bandFilter === 'issues') return m.band === 'danger' || m.band === 'warning';
          return m.band === bandFilter;
        })
        .map((m, idx) => ({ m, layer: layer.layer, key: `${layer.layer}-${m.object_a}-${m.object_b ?? ''}-${idx}` })),
    );
  }, [selected, activeLayerTab, bandFilter]);

  function toggleGroup(id: string) {
    setCollapsedGroups((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  function selectMeasurement(m: Measurement, label: string, key: string) {
    setActivePointKey(key);
    const val = formatMmMil(m.value_mm, language);
    const valText = val.mil ? `${val.mm} (${val.mil})` : val.mm;
    onSelectIssue({
      code: 'JLCDFM_COMPARISON',
      severity: bandSeverity[m.band],
      message: `${label}: ${valText} · ${m.object_a}${m.object_b ? ` ↔ ${m.object_b}` : ''}`,
      location: m.location,
    });
  }

  return (
    <div className="pcb-jlc-comparison pcb-dfm-check">
      {error ? <p className="pcb-dfm-error" role="alert">{uiText(`DFM 検査を取得できませんでした: ${error}`, `Failed to load DFM comparison: ${error}`)}</p> : null}
      {loading && !report ? <p className="pcb-dfm-loading">{uiText('基板データを JLCDFM ルールで解析しています…', 'Analyzing board geometry against JLCDFM rules…')}</p> : null}

      {report ? (
        <>
          <div className="pcb-dfm-top-fixed">
          {/* JLCDFM-style 3-band summary KPI strip */}
          <div className="pcb-dfm-kpi-strip" role="group" aria-label={uiText('DFM 結果サマリー', 'DFM result summary')}>
            <button
              type="button"
              className={`pcb-dfm-kpi pcb-dfm-kpi-danger ${bandFilter === 'danger' ? 'is-active' : ''}`}
              onClick={() => setBandFilter((cur) => (cur === 'danger' ? 'all' : 'danger'))}
            >
              <span className="pcb-dfm-kpi-count">{summary.totals.danger}</span>
              <span className="pcb-dfm-kpi-label">{labelText('danger')}</span>
              <span className="pcb-dfm-kpi-sub">{uiText(`${summary.dangerCats} 項目`, `${summary.dangerCats} items`)}</span>
            </button>
            <button
              type="button"
              className={`pcb-dfm-kpi pcb-dfm-kpi-warning ${bandFilter === 'warning' ? 'is-active' : ''}`}
              onClick={() => setBandFilter((cur) => (cur === 'warning' ? 'all' : 'warning'))}
            >
              <span className="pcb-dfm-kpi-count">{summary.totals.warning}</span>
              <span className="pcb-dfm-kpi-label">{labelText('warning')}</span>
              <span className="pcb-dfm-kpi-sub">{uiText(`${summary.warningCats} 項目`, `${summary.warningCats} items`)}</span>
            </button>
            <button
              type="button"
              className={`pcb-dfm-kpi pcb-dfm-kpi-good ${bandFilter === 'good' ? 'is-active' : ''}`}
              onClick={() => setBandFilter((cur) => (cur === 'good' ? 'all' : 'good'))}
            >
              <span className="pcb-dfm-kpi-count">{summary.totals.good}</span>
              <span className="pcb-dfm-kpi-label">{labelText('good')}</span>
              <span className="pcb-dfm-kpi-sub">{uiText(`${summary.goodCats} 項目`, `${summary.goodCats} items`)}</span>
            </button>
          </div>

          {/* Filter bar */}
          <div className="pcb-dfm-filterbar">
            <div className="pcb-dfm-filter-chips">
              <button type="button" className={bandFilter === 'all' ? 'is-active' : ''} onClick={() => setBandFilter('all')}>{uiText('すべて', 'All')}</button>
              <button type="button" className={bandFilter === 'issues' ? 'is-active' : ''} onClick={() => setBandFilter('issues')}>{uiText('異常のみ', 'Issues only')} ({summary.totals.danger + summary.totals.warning})</button>
            </div>
            {summary.unavailableCats > 0 ? (
              <label className="pcb-dfm-toggle">
                <input type="checkbox" checked={!hideUnavailable} onChange={(e) => setHideUnavailable(!e.target.checked)} />
                {uiText('未対応', 'Unavailable')} ({summary.unavailableCats})
              </label>
            ) : null}
            <button type="button" className="pcb-dfm-run-btn" disabled={loading} onClick={() => setRun((n) => n + 1)}>
              {loading ? uiText('検査中…', 'Checking…') : uiText('再チェック', 'Recheck')}
            </button>
          </div>
          </div>

          <div className="pcb-dfm-scroll-body">
          {/* JLCDFM-style categorized inspection checklist */}
          <div className="pcb-dfm-tree" role="region" aria-label={uiText('DFM 検査項目一覧', 'DFM checklist')}>
            {groupOrder.map(({ id: groupId, label, sub }) => {
              const cats = filteredCategories.filter((c) => c.group === groupId);
              if (cats.length === 0) return null;
              const collapsed = collapsedGroups.has(groupId);
              const gDanger = cats.reduce((acc, c) => acc + (c.total?.danger ?? c.displayed?.danger ?? 0), 0);
              const gWarning = cats.reduce((acc, c) => acc + (c.total?.warning ?? c.displayed?.warning ?? 0), 0);
              const gGood = cats.reduce((acc, c) => acc + (c.total?.good ?? c.displayed?.good ?? 0), 0);
              return (
                <section key={groupId} className="pcb-dfm-group">
                  <button
                    type="button"
                    className="pcb-dfm-group-head"
                    aria-expanded={!collapsed}
                    onClick={() => toggleGroup(groupId)}
                  >
                    <span className="pcb-dfm-chevron" aria-hidden="true">{collapsed ? '▸' : '▾'}</span>
                    <span className="pcb-dfm-group-name">{label}</span>
                    {sub ? <span className="pcb-dfm-group-sub">{sub}</span> : null}
                    <span className="pcb-dfm-group-counts">
                      {gDanger > 0 ? <span className="pcb-dfm-pill pcb-dfm-pill-danger">{gDanger}</span> : null}
                      {gWarning > 0 ? <span className="pcb-dfm-pill pcb-dfm-pill-warning">{gWarning}</span> : null}
                      {gGood > 0 ? <span className="pcb-dfm-pill pcb-dfm-pill-good">{gGood}</span> : null}
                      {gDanger === 0 && gWarning === 0 && gGood === 0 ? <span className="pcb-dfm-pill pcb-dfm-pill-muted">0</span> : null}
                    </span>
                  </button>
                  {!collapsed ? (
                    <ul className="pcb-dfm-cat-list">
                      {cats.map((c) => {
                        const st = categoryStatus(c);
                        const vals = c.total ?? c.displayed;
                        const milSpec = c.ranges?.observed_mil
                          ? `${c.ranges.observed_mil[0]}/${c.ranges.observed_mil[1]} mil`
                          : null;
                        return (
                          <li key={c.id}>
                            <div className={`pcb-dfm-cat-row-wrap ${selectedId === c.id ? 'is-selected' : ''}`}>
                              <button
                                type="button"
                                className={`pcb-dfm-cat-row ${selectedId === c.id ? 'is-selected' : ''}`}
                                aria-pressed={selectedId === c.id}
                                onClick={() => { userSelectedRef.current = true; setSelectedId(c.id); }}
                              >
                                <span className={`pcb-dfm-dot pcb-dfm-dot-${st}`} aria-hidden="true" />
                                <span className="pcb-dfm-cat-main">
                                  <span className="pcb-dfm-cat-label">{c.label}</span>
                                  <span className="pcb-dfm-cat-meta">
                                    {c.coverage === 'unavailable'
                                      ? uiText('未対応', 'Unavailable')
                                      : milSpec
                                        ? milSpec
                                        : c.coverage === 'model_invariant'
                                          ? uiText('生成規則', 'Rule-based')
                                          : uiText('一部対象', 'Partial')}
                                  </span>
                                </span>
                                <span className="pcb-dfm-cat-pills">
                                  {vals ? (
                                    <>
                                      <span className={`pcb-dfm-cell pcb-dfm-cell-danger ${vals.danger === 0 ? 'is-zero' : ''}`}>{vals.danger}</span>
                                      <span className={`pcb-dfm-cell pcb-dfm-cell-warning ${vals.warning === 0 ? 'is-zero' : ''}`}>{vals.warning}</span>
                                      <span className={`pcb-dfm-cell pcb-dfm-cell-good ${vals.good === 0 ? 'is-zero' : ''}`}>{vals.good}</span>
                                    </>
                                  ) : (
                                    <span className="pcb-dfm-cell is-zero">—</span>
                                  )}
                                </span>
                              </button>
                              <HelpTip text={c.note} label={uiText(`${c.label}の説明`, `About ${c.label}`)} />
                            </div>
                          </li>
                        );
                      })}
                    </ul>
                  ) : null}
                </section>
              );
            })}
            {filteredCategories.length === 0 ? (
              <p className="pcb-dfm-empty-filter">{uiText('この条件に一致する項目はありません。', 'No items match the current filter.')}</p>
            ) : null}
          </div>

          {/* Selected category JLCDFM detail & visual rule scale */}
          {selected ? (
            <section ref={detailRef} className="pcb-dfm-detail" aria-label={uiText(`${selected.label}の詳細`, `${selected.label} details`)}>
              <div className="pcb-dfm-detail-head">
                <div className="pcb-dfm-detail-title">
                  <h4>{selected.label}</h4>
                  <HelpTip text={selected.note} label={uiText(`${selected.label}の説明`, `About ${selected.label}`)} />
                </div>
                <span className="pcb-dfm-detail-total">
                  {uiText(
                    `計測 ${selected.total ? count(selected.total) : 0} 件`,
                    `${selected.total ? count(selected.total) : 0} measured`,
                  )}
                </span>
              </div>

              {selected.ranges ? (
                <div className="pcb-dfm-scale" aria-label={uiText('判定基準レンジ', 'Threshold ranges')}>
                  <div className="pcb-dfm-scale-seg pcb-dfm-scale-danger">
                    <span>{labelText('danger')}</span>
                    <strong>{selected.ranges.thresholds_inclusive ? '≤' : '<'} {selected.ranges.danger_below_mm.toFixed(3)}mm</strong>
                    {selected.ranges.observed_mil ? <small>({selected.ranges.observed_mil[0]} mil)</small> : null}
                  </div>
                  <div className="pcb-dfm-scale-seg pcb-dfm-scale-warning">
                    <span>{labelText('warning')}</span>
                    <strong>{selected.ranges.thresholds_inclusive ? '≤' : '<'} {selected.ranges.warning_below_mm.toFixed(3)}mm</strong>
                    {selected.ranges.observed_mil ? <small>({selected.ranges.observed_mil[1]} mil)</small> : null}
                  </div>
                  <div className="pcb-dfm-scale-seg pcb-dfm-scale-good">
                    <span>{labelText('good')}</span>
                    <strong>{selected.ranges.thresholds_inclusive ? '>' : '≥'} {selected.ranges.warning_below_mm.toFixed(3)}mm</strong>
                    {selected.ranges.observed_mil ? <small>({selected.ranges.observed_mil[2]} mil+)</small> : null}
                  </div>
                </div>
              ) : null}

              {selected.layers.length > 1 ? (
                <div className="pcb-dfm-layer-tabs" role="tablist" aria-label={uiText('対象層', 'Layers')}>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={activeLayerTab === 'all'}
                    onClick={() => setActiveLayerTab('all')}
                  >
                    {uiText('全層', 'All layers')} ({selected.layers.reduce((a, l) => a + l.samples.length, 0)})
                  </button>
                  {selected.layers.map((layer) => (
                    <button
                      key={layer.layer}
                      type="button"
                      role="tab"
                      aria-selected={activeLayerTab === layer.layer}
                      onClick={() => setActiveLayerTab(layer.layer)}
                    >
                      {layerShortName(layer.layer)} ({layer.measured_count})
                    </button>
                  ))}
                </div>
              ) : null}

              {selectedSamples.length > 0 ? (
                <div className="pcb-dfm-sample-list">
                  {selectedSamples.map(({ m, layer, key }) => {
                    const fmt = formatMmMil(m.value_mm, language);
                    return (
                      <button
                        type="button"
                        key={key}
                        className={`pcb-dfm-sample pcb-dfm-sample-${m.band} ${activePointKey === key ? 'is-active' : ''}`}
                        onClick={() => selectMeasurement(m, selected.label, key)}
                      >
                        <span className={`pcb-dfm-band-tag pcb-dfm-band-${m.band}`}>{bandLabels[m.band]}</span>
                        <span className="pcb-dfm-sample-val">
                          <strong>{fmt.mm}</strong>
                          {fmt.mil ? <small>{fmt.mil}</small> : null}
                        </span>
                        <span className="pcb-dfm-sample-layer">{layerShortName(layer)}</span>
                        <span className="pcb-dfm-sample-obj">{m.object_a}{m.object_b ? ` ↔ ${m.object_b}` : ''}</span>
                        <span className="pcb-dfm-jump" aria-hidden="true">⌖</span>
                      </button>
                    );
                  })}
                </div>
              ) : (
                <p className="pcb-dfm-empty-detail">
                  {selected.coverage === 'unavailable'
                    ? uiText(
                        'この項目の自動形状認識は未対応です（合格 0 件とは異なります）。',
                        'Automatic geometry recognition is not supported for this item (this is not a 0-issue pass).',
                      )
                    : uiText(
                        'この計測範囲・フィルタ条件に一致する項目はありません。',
                        'No items match this measurement window or filter.',
                      )}
                </p>
              )}

              {selected.layers.map((layer) =>
                layer.display_cutoff_tie ? (
                  <details key={`tie-${layer.layer}`} className="pcb-jlc-notes">
                    <summary>
                      {uiText(
                        `${layerShortName(layer.layer)} 同値候補：${layer.display_cutoff_tie.eligible_count}件中 ${layer.display_cutoff_tie.shown_count}件表示`,
                        `${layerShortName(layer.layer)} tie candidates: showing ${layer.display_cutoff_tie.shown_count} of ${layer.display_cutoff_tie.eligible_count}`,
                      )}
                    </summary>
                    <p>
                      {uiText(
                        `上限位置 ${bandLabels[layer.display_cutoff_tie.band]} ${layer.display_cutoff_tie.value_mm.toFixed(6)} mm に未表示 ${layer.display_cutoff_tie.omitted_count} 件があります。`,
                        `${layer.display_cutoff_tie.omitted_count} additional items tie at ${bandLabels[layer.display_cutoff_tie.band]} ${layer.display_cutoff_tie.value_mm.toFixed(6)} mm.`,
                      )}
                    </p>
                    {layer.display_cutoff_tie.candidates.map((m, i) => (
                      <button
                        type="button"
                        key={`cutoff-${layer.layer}-${m.object_a}-${i}`}
                        className={`pcb-dfm-sample pcb-dfm-sample-${m.band}`}
                        onClick={() => selectMeasurement(m, selected.label, `cutoff-${layer.layer}-${i}`)}
                      >
                        <span className={`pcb-dfm-band-tag pcb-dfm-band-${m.band}`}>{bandLabels[m.band]}</span>
                        <span className="pcb-dfm-sample-val"><strong>{m.value_mm?.toFixed(4)} mm</strong></span>
                        <span className="pcb-dfm-sample-obj">{m.object_a}{m.object_b ? ` ↔ ${m.object_b}` : ''}</span>
                      </button>
                    ))}
                  </details>
                ) : null,
              )}
            </section>
          ) : null}

          {/* Reference checks & scope disclosure */}
          {report.reference_checks?.map((rawCheck) => {
            const check = localizeDfmReferenceCheck(rawCheck, language);
            return (
              <details key={check.id} className="pcb-jlc-reference">
                <summary className="pcb-dfm-ref-summary">
                  <span>{uiText(`${check.label}：${check.total_candidates}組（参考）`, `${check.label}: ${check.total_candidates} pairs (reference)`)}</span>
                  <HelpTip text={check.note} label={uiText(`${check.label}の説明`, `About ${check.label}`)} />
                </summary>
                <p>
                  {uiText(
                    `基準 ${check.criterion_mm.toFixed(4)} mm 未満の候補。${check.minimum_gap_mm === null ? '候補なし。' : `最小 ${check.minimum_gap_mm.toFixed(5)} mm。`}`,
                    `Candidates below ${check.criterion_mm.toFixed(4)} mm. ${check.minimum_gap_mm === null ? 'No candidates.' : `Minimum ${check.minimum_gap_mm.toFixed(5)} mm.`}`,
                  )}
                </p>
                {check.layers.map((layer) => (
                  <div key={layer.layer}>
                    <h5>{layerShortName(layer.layer)} — {layer.samples.length} / {layer.measured_count}</h5>
                    {layer.samples.map((m, i) => (
                      <button
                        key={`${m.object_a}-${m.object_b}-${i}`}
                        type="button"
                        className="pcb-dfm-sample"
                        onClick={() => onSelectIssue({ code: 'MASK_GEOMETRY_REFERENCE', severity: 'info', message: check.label, location: m.location })}
                      >
                        <span className="pcb-dfm-sample-val"><strong>{m.value_mm.toFixed(4)} mm</strong></span>
                        <span className="pcb-dfm-sample-obj">{m.object_a} ↔ {m.object_b}{m.mapped_pad ? ` (${m.mapped_pad})` : ''}</span>
                      </button>
                    ))}
                  </div>
                ))}
              </details>
            );
          })}

          <details className="pcb-jlc-notes">
            <summary>{uiText('検査プロファイル・範囲と制限', 'Profile, scope, and limitations')}</summary>
            <p>
              {uiText(
                `製造可否と POFV 工程確認は「製造判定 (DRC)」タブで確認してください。項目・層ごとに低い値から最大 ${report.sample_limit_per_layer} 件を表示します。`,
                `Use the Design Rules (DRC) tab for fabrication sign-off and POFV confirmation. Shows up to ${report.sample_limit_per_layer} smallest values per item and layer.`,
              )}
            </p>
            {report.mask_comparison_scope ? (
              <p>
                {uiText(
                  `単体開口 ${report.mask_comparison_scope.single_aperture_windows} 個／合成図形 ${report.mask_comparison_scope.region_windows} 個／比較対象 ${report.mask_comparison_scope.compared_aperture_windows} 個`,
                  `${report.mask_comparison_scope.single_aperture_windows} single openings / ${report.mask_comparison_scope.region_windows} composite regions / ${report.mask_comparison_scope.compared_aperture_windows} compared`,
                )}
              </p>
            ) : null}
            <ul>{report.notes.map((n) => <li key={n}>{localizeDfmReportNote(n, language)}</li>)}</ul>
            <p>
              {uiText(
                `専用マスク図形: ${report.dedicated_mask_graphics}個 · 入力ハッシュ: ${report.input_sha256.slice(0, 16)}`,
                `Dedicated mask graphics: ${report.dedicated_mask_graphics} · Input SHA-256: ${report.input_sha256.slice(0, 16)}`,
              )}
            </p>
          </details>
          </div>
        </>
      ) : null}
    </div>
  );
}
