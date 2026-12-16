import { WorkspaceIcon } from '../../project/WorkspaceIcon';
import {colorTransferLimits,isColorLayerIssue} from '../colorSilk';
import type { ViaInPadPlan } from '../usePcbDesignRules';
import type { PcbVia } from '../types';
import { diagnosticMessage, diagnosticHint, diagnosticSeverity } from '../../common/diagnostics';
import { useEffect, useRef, useState } from 'react';
import { drcCodeMeta } from '../drcCheckModel';
import { useLanguage, useText } from '../../common/language';
import { WorkspaceDialog } from '../../project/WorkspaceDialog';
import { apiError } from '../../common/projectTransfer';
import { downloadBlob, filesZip } from '../../common/downloadFiles';

type Issue = { code: string; severity?: string; message: string; hint?: string;
  location?: { via_id?: string; trace_id?: string; part_id?: string };
  detail?: { collision?: { other?: { pad?: string } } };
};
// The API omits blocking_issues when the fabrication gate passes.
type Gerber = { submission_files?: Record<string, string>; files: Record<string, string>; release_eligible: boolean; blocking_issues?: Issue[] };
type CheckedExport = { gerber: Gerber; revision: string; issues: Issue[] };

const blockerGuidance: Record<string, { titleKey: string; actionKey: string }> = {
  BOARD_DESIGN_RULES_LAYER_MISMATCH: {
    titleKey: 'manufacturing.BOARD_DESIGN_RULES_LAYER_MISMATCH.title',
    actionKey: 'manufacturing.BOARD_DESIGN_RULES_LAYER_MISMATCH.action',
  },
  BOARD_FABRICATION_PROFILE_INVALID: {
    titleKey: 'manufacturing.BOARD_FABRICATION_PROFILE_INVALID.title',
    actionKey: 'manufacturing.BOARD_FABRICATION_PROFILE_INVALID.action',
  },
  MFG_HDI_STACKUP_REQUIRED: {
    titleKey: 'manufacturing.MFG_HDI_STACKUP_REQUIRED.title',
    actionKey: 'manufacturing.MFG_HDI_STACKUP_REQUIRED.action',
  },
  BOARD_PART_OVERLAP: {
    titleKey: 'manufacturing.BOARD_PART_OVERLAP.title',
    actionKey: 'manufacturing.BOARD_PART_OVERLAP.action',
  },
  DFM_VIA_IN_PAD_PROCESS: {
    titleKey: 'manufacturing.DFM_VIA_IN_PAD_PROCESS.title',
    actionKey: 'manufacturing.DFM_VIA_IN_PAD_PROCESS.action',
  },
  DFM_CHECKS_DISABLED: {
    titleKey: 'manufacturing.DFM_CHECKS_DISABLED.title',
    actionKey: 'manufacturing.DFM_CHECKS_DISABLED.action',
  },
  BOARD_NET_UNROUTED: {
    titleKey: 'manufacturing.BOARD_NET_UNROUTED.title',
    actionKey: 'manufacturing.BOARD_NET_UNROUTED.action',
  },
  MFG_PTH_DRILL_UNSUPPORTED: {
    titleKey: 'manufacturing.MFG_PTH_DRILL_UNSUPPORTED.title',
    actionKey: 'manufacturing.MFG_PTH_DRILL_UNSUPPORTED.action',
  },
  MFG_IMPORT_INCOMPLETE: {
    titleKey: 'manufacturing.MFG_IMPORT_INCOMPLETE.title',
    actionKey: 'manufacturing.MFG_IMPORT_INCOMPLETE.action',
  },
};

function distinctIssues(issues: Issue[]): Issue[] {
  return [...new Map(issues.map(issue => [JSON.stringify(issue), issue])).values()];
}

export function PcbManufacturing({ layers,vias,viaPlan,color, projectId, output=projectId, flush, onClose }: {
  layers:number;viaPlan?:ViaInPadPlan;vias:readonly PcbVia[];color?:boolean; projectId: string; output?:string; flush: () => Promise<void>; onClose: () => void;
}) {
  const limits=colorTransferLimits(layers,vias,viaPlan);
  const language = useLanguage();
  const hint = (issue: Issue) => diagnosticHint(issue, language, drcCodeMeta(issue.code,language).description);
  const uiText = useText();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [viaProcess,setViaProcess]=useState<{revision:string;content:string;name:string}|null>(null);
  const [notice, setNotice] = useState('');
  const [submitted, setSubmitted] = useState(false);
  const [issues, setIssues] = useState<Issue[]>([]);
  const [blockers, setBlockers] = useState<Issue[]>([]);
  const [checked, setChecked] = useState<CheckedExport | null>(null);
  const [disposition, setDisposition] = useState('');
  const resultRef = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!busy && (error || notice || checked)) resultRef.current?.scrollIntoView({block: 'nearest'});
  }, [busy, error, notice, checked]);
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;
  async function json<T>(path: string): Promise<T> {
    const response = await fetch(`${base}${path}`);
    if (!response.ok) {
      const body = await response.clone().json().catch(() => null);
      if (path === '/export/gerber' && response.status === 422) {
        if (body?.error === 'COLOR_SILK_EXPORT_UNVERIFIED') throw new Error(uiText('silk.hold'));
        const findings: Issue[] = Array.isArray(body?.issues) ? body.issues : [];
        setBlockers(findings);
        setIssues(previous => distinctIssues([...previous, ...findings]));
        throw new Error(findings.length
          ? uiText('ui.manufacturing_export_stopped_there_are_0_unresolved', findings.length)
          : uiText('ui.manufacturing_export_requirements_are_not_met_please'));
      }
      if (Array.isArray(body?.issues)) setIssues(body.issues);
      throw await apiError(response);
    }
    return response.json();
  }
  async function run(action: () => Promise<void>) {
    if (busy) return;
    setBlockers([]); setBusy(true); setError(''); setNotice(''); setSubmitted(false);
    try { await flush(); await action(); }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  }
  const revision = async () => (await json<{ current_revision: string }>('/export/freshness?revision=')).current_revision;
  async function save(result: CheckedExport) {
    if (await revision() !== result.revision) {
      setChecked(null);
      throw new Error(uiText('ui.the_design_changed_after_verification_please_verify'));
    }
    const files = { ...result.gerber.files, ...result.gerber.submission_files, 'air-eda-validation.json': JSON.stringify({
      project_id: projectId, project_revision: result.revision, exported_at: new Date().toISOString(),
      validation_and_board_issues: result.issues, warning_disposition: disposition.trim() || null,
      release_eligible: result.gerber.release_eligible,
    }, null, 2) };
    downloadBlob(filesZip(files), `${output}-gerber.zip`);
    setChecked(null); setSubmitted(true); setNotice(uiText('ui.ready_for_submission_exported_gerber_drill_files'));
  }
  async function checkAndExport(bridge=false) {
    setViaProcess(null); setChecked(null); setIssues([]); setBlockers([]); setDisposition('');
    const before = await revision();
    const validation = await json<{ report: { issues: Issue[] } }>('/validation');
    const board = await json<{ report: { issues: Issue[] } }>('/board/design-check');
    const combined = distinctIssues([...validation.report.issues, ...board.report.issues]);
    setIssues(combined);
    // Keep all diagnostics visible, but only count issues that block this output.
    const errors = combined.filter(issue => issue.severity?.toLowerCase() === 'error'
      && !(bridge && layers > 4 && isColorLayerIssue(issue)));
    if (errors.length) {
      setBlockers(errors);
      throw new Error(uiText('ui.0_verification_error_s_found_fix_them', errors.length));
    }
    if (bridge) {
      try {
        const {exportColor} = await import('../exportColor');
        const {file,name,process,limits:actualLimits} = await exportColor(base,json,revision);
        if (await revision()!==before) throw Error('silk.retry');
        if(JSON.stringify(limits)!==JSON.stringify(actualLimits))throw Error('silk.retry');
        downloadBlob(file, name+'.eext');
        if(process)setViaProcess({revision:before,content:process,name});
        setNotice(uiText('bridge.done',name));
      } catch (e) {
        const key=e instanceof Error ? e.message : '';
        throw Error(uiText(/^(bridge\.|silk\.)/.test(key)?key:'silk.retry'));
      }
      return;
    }
    if (color) {
      setNotice(uiText('mfg.checked'));
      return;
    }
    // Never use preview=true: the server enforces the full fabrication gate.
    const gerber = await json<Gerber>('/export/gerber');
    if (!gerber.release_eligible || (gerber.blocking_issues ?? []).length) {
      setBlockers(gerber.blocking_issues ?? []);
      setIssues(distinctIssues([...combined, ...(gerber.blocking_issues ?? [])]));
      throw new Error(uiText('ui.manufacturing_export_requirements_are_not_met'));
    }
    if (!gerber.submission_files?.['board-inspection.json'] || !gerber.submission_files['fabrication-requirements.md']) {
      throw new Error(uiText('ui.missing_submission_documents_update_the_api'));
    }
    const report = JSON.parse(gerber.submission_files['board-inspection.json']);
    if (report.revision !== before || report.project !== projectId || report.status !== 'ready_for_submission') {
      throw new Error(uiText('ui.inspection_report_does_not_match_the_design'));
    }
    const result = { gerber, revision: before, issues: combined };
    if (await revision() !== before) throw new Error(uiText('ui.the_design_changed_during_verification_please_run'));
    if (combined.some(issue => issue.severity?.toLowerCase() === 'warning')) setChecked(result);
    else await save(result);
  }
  return <WorkspaceDialog title={uiText('ui.manufacturing_export')} onClose={onClose} busy={busy}>
    <div className="pcb-manufacturing">
      <section className="mfg-section">
        <h3><WorkspaceIcon name="board" />{uiText('mfg.fabrication')}
          {color && <span className="mfg-tag">{uiText('mfg.unavailable')}</span>}
        </h3>
        <p>{uiText(color ? 'mfg.colorHold' : 'ui.saves_current_edits_and_exports_data_that')}</p>
        <button className={color ? 'ws-secondary' : 'ws-primary'} disabled={busy} onClick={() => void run(checkAndExport)}>
          {!color && <WorkspaceIcon name="download" size={16} />}
          {uiText(color ? 'mfg.check' : 'ui.run_drc_and_dfm_export_submission_zip')}
        </button>
      </section>
      {color && <section className="mfg-section">
        <h3><WorkspaceIcon name="clone" />{uiText('silk.title')} · EasyEDA Pro
          {limits.length > 0 && <span className="mfg-tag mfg-review">{uiText('mfg.review')}</span>}
        </h3>
        <p>{uiText('bridge.info')}</p>
        {limits.length > 0 && <ul className="mfg-limits">
          {limits.map(key => <li key={key}>{key === 'silk.layers' ? uiText('mfg.layerLimit', layers) : uiText('mfg.viaLimit')}</li>)}
        </ul>}
        <button className="ws-primary" disabled={busy} onClick={()=>void run(()=>checkAndExport(true))}>
          <WorkspaceIcon name="download" size={16} />
          {uiText(limits.length?'bridge.preview':'bridge.button')}
        </button>
        {viaProcess && <>
          <p className="ws-help">{uiText('bridge.processInfo')}</p>
          <button className="ws-secondary" disabled={busy} onClick={()=>void run(async()=>{
            if(await revision()!==viaProcess.revision)throw Error(uiText('silk.retry'));
            downloadBlob(new Blob([viaProcess.content],{type:'application/json'}),viaProcess.name+'-via-process.json');
          })}>{uiText('bridge.process')}</button>
        </>}
      </section>}
      <section className="mfg-section">
      <h3><WorkspaceIcon name="footprint" />{uiText('mfg.assembly')}</h3>
      <p>{uiText('ui.verify_against_your_assembly_house_s_component')}</p>
      <div className="pcb-manufacturing-actions">
        <button className="ws-secondary" disabled={busy} onClick={() => void run(async () => {
          const response = await fetch(`${base}/export/bom`);
          if (!response.ok) throw await apiError(response);
          downloadBlob(await response.blob(), `${output}-bom.csv`); setNotice(uiText('ui.exported_bom'));
        })}><WorkspaceIcon name="download" size={16} />{uiText('ui.bom_csv')}</button>
        <button className="ws-secondary" disabled={busy} onClick={() => void run(async () => {
          const data = await json<{ content: string }>('/export/placement');
          downloadBlob(new Blob([data.content], { type: 'text/csv;charset=utf-8' }), `${output}-placement.csv`); setNotice(uiText('ui.exported_placement_csv'));
        })}><WorkspaceIcon name="download" size={16} />{uiText('ui.placement_csv')}</button>
      </div>
      </section>
      {busy && <p role="status">{uiText('ui.saving_verifying_exporting')}</p>}
      {!blockers.length && (error || notice || checked) && <section ref={resultRef}>
        {error && <div className="ws-alert" role="alert">{error}</div>}
        {notice && <div role="status" className={submitted ? 'pcb-submission-ok' : undefined}>{notice}</div>}
        {checked && <strong role="status">{uiText('ui.design_review_needed')}</strong>}
      </section>}
      {blockers.length > 0 && <section ref={resultRef} className="pcb-manufacturing-blockers" aria-label={uiText('ui.blocking_items')}>
        <h3 role="alert">{uiText('ui.blocking_items_0', blockers.length)}</h3>
        {blockers.some(i => i.severity?.toLowerCase() === 'warning') &&
          <p>{uiText('ui.even_when_listed_as_warning_during_checks')}</p>}
        {[...new Set(blockers.map(issue => issue.code))].map(code => {
          const group = blockers.filter(issue => issue.code === code);
          const guidance = blockerGuidance[code];
          return <details key={code} open={group.length <= 4}>
            <summary>{guidance ? uiText(guidance.titleKey) : drcCodeMeta(code,language).label}{uiText('ui.0_3', group.length)}</summary>
            {guidance && <p>{uiText(guidance.actionKey)}</p>}
            <ul className="pcb-manufacturing-issues">{group.map((issue, i) => <li key={i}>
              <p>{diagnosticMessage(issue, language)}</p>
              {issue.location?.via_id && <p>{uiText('ui.via_2')} <code>{issue.location.via_id}</code>{issue.detail?.collision?.other?.pad && uiText('ui.pad_0', issue.detail.collision.other.pad)}</p>}
              {issue.hint && <small>{hint(issue)}</small>}
            </li>)}</ul>
          </details>;
        })}
      </section>}
      {issues.length > 0 && <details open={!blockers.length && issues.length < 20}><summary>{uiText('ui.all_verification_results_0', issues.length)}</summary><ul className="pcb-manufacturing-issues">{issues.map((issue, i) => <li key={i}><strong>{diagnosticSeverity(issue.severity,language)} · {drcCodeMeta(issue.code,language).label}</strong><p>{diagnosticMessage(issue, language)}</p>{issue.hint && <small>{hint(issue)}</small>}</li>)}</ul></details>}
      {checked && <div>
        <label>{uiText('ui.warning_disposition_rationale_included_in_zip_validation')}<textarea value={disposition} onChange={event => setDisposition(event.target.value)} disabled={busy} /></label>
        <button className="ws-primary" disabled={busy || !disposition.trim()} onClick={() => void run(() => save(checked))}>{uiText('ui.record_disposition_export_zip')}</button>
      </div>}
    </div>
  </WorkspaceDialog>;
}
