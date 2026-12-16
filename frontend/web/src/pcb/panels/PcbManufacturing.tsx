import { diagnosticMessage, diagnosticHint, diagnosticSeverity } from '../../common/diagnostics';
import { useState } from 'react';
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

const blockerGuidance: Record<string, { title: string; titleEn: string; action: string; actionEn: string }> = {
  BOARD_DESIGN_RULES_LAYER_MISMATCH: {
    title:'層数と設計ルールが一致しません',titleEn:'Layer count mismatch',
    action:'PCB設定の銅層数を確認し、設計ルールで対応する製造プロファイルを適用してください。',actionEn:'Check Copper Layers and apply the matching manufacturing profile in Design Rules.',
  },
  BOARD_FABRICATION_PROFILE_INVALID: {
    title:'製造条件が基板と一致しません',titleEn:'Incompatible fabrication profile',
    action:'設計ルールで製造プロファイル、ビア構成、実積層表を確認してください。',actionEn:'Review the fabrication profile, via spans and physical stackup in Design Rules.',
  },
  MFG_HDI_STACKUP_REQUIRED: {
    title: 'HDI積層条件の指定が必要です', titleEn: 'HDI build-up required',
    action: '設計ルールでENIGと積層条件を指定してください。既存の積層表がある場合は仕上げを確認してください。',
    actionEn: 'Specify ENIG and build-up requirements or correct the finish on the physical stackup.',
  },
  BOARD_PART_OVERLAP: {
    title: '部品の配置領域の重なり',
    titleEn: 'Component Courtyard Overlap',
    action: '対象部品の配置領域（コートヤード）を確認し、配置と接続を修正してください。',
    actionEn: 'Check the affected components’ courtyard areas and fix their placement and connections.',
  },
  DFM_VIA_IN_PAD_PROCESS: {
    title: 'パッド内ビアの工程・形状を確認',
    titleEn: 'Via-in-Pad Process Unconfirmed',
    action: '工程を指定し、穴が同じネットのパッド内に収まり、充填とキャップが設定されていることを確認してください。',
    actionEn: 'Specify the process and check same-net containment, filling and capping.',
  },
  DFM_CHECKS_DISABLED: {
    title: '製造チェックが無効',
    titleEn: 'Manufacturing Checks Disabled',
    action: '設計ルールの製造チェックを有効にし、検査を実行してください。',
    actionEn: 'Enable manufacturing checks in the design rules and run verification.',
  },
  BOARD_NET_UNROUTED: {
    title: '未接続の配線',
    titleEn: 'Unrouted Nets',
    action: '対象ネットの未接続パッドを確認し、配線を完成させてください。',
    actionEn: 'Inspect unrouted pads on the affected net and complete routing.',
  },
  MFG_PTH_DRILL_UNSUPPORTED: {
    title: '出力できないスルーホール穴形状',
    titleEn: 'Unsupported Plated Through-Hole Shape',
    action: '穴径・長穴形状の定義を確認してください。穴を省略した製造データは出力できません。',
    actionEn: 'Check the drill diameter and slot shape definition. Manufacturing outputs cannot omit holes.',
  },
  MFG_IMPORT_INCOMPLETE: {
    title: 'インポートで再現できていない要素',
    titleEn: 'Incomplete Import Elements',
    action: 'インポートレポートに記録された要素を確認し、元の設計との差を解消してください。',
    actionEn: 'Check the elements recorded in the import report and resolve differences from the original design.',
  },
};

function distinctIssues(issues: Issue[]): Issue[] {
  return [...new Map(issues.map(issue => [JSON.stringify(issue), issue])).values()];
}

export function PcbManufacturing({ projectId, output=projectId, flush, onClose }: {
  projectId: string; output?:string; flush: () => Promise<void>; onClose: () => void;
}) {
  const language = useLanguage();
  const hint = (issue: Issue) => diagnosticHint(issue, language, drcCodeMeta(issue.code,language).description);
  const uiText = useText();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [submitted, setSubmitted] = useState(false);
  const [issues, setIssues] = useState<Issue[]>([]);
  const [blockers, setBlockers] = useState<Issue[]>([]);
  const [checked, setChecked] = useState<CheckedExport | null>(null);
  const [disposition, setDisposition] = useState('');
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;
  async function json<T>(path: string): Promise<T> {
    const response = await fetch(`${base}${path}`);
    if (!response.ok) {
      const body = await response.clone().json().catch(() => null);
      if (path === '/export/gerber' && response.status === 422) {
        const findings: Issue[] = Array.isArray(body?.issues) ? body.issues : [];
        setBlockers(findings);
        setIssues(previous => distinctIssues([...previous, ...findings]));
        throw new Error(findings.length
          ? uiText(
            `製造出力を停止しました。未解決の項目が${findings.length}件あります。下の「出力を止めている項目」を確認してください。`,
            `Manufacturing export stopped. There are ${findings.length} unresolved item(s). Check "Blocking items" below.`,
          )
          : uiText('製造出力の条件を満たしていません。検査結果を確認してください。', 'Manufacturing export requirements are not met. Please check the verification results.'));
      }
      if (Array.isArray(body?.issues)) setIssues(body.issues);
      throw await apiError(response);
    }
    return response.json();
  }
  async function run(action: () => Promise<void>) {
    if (busy) return;
    setBusy(true); setError(''); setNotice(''); setSubmitted(false);
    try { await flush(); await action(); }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  }
  const revision = async () => (await json<{ current_revision: string }>('/export/freshness?revision=')).current_revision;
  async function save(result: CheckedExport) {
    if (await revision() !== result.revision) {
      setChecked(null);
      throw new Error(uiText('検証後に設計が変更されました。もう一度検証して出力してください。', 'The design changed after verification. Please verify and export again.'));
    }
    const files = { ...result.gerber.files, ...result.gerber.submission_files, 'air-eda-validation.json': JSON.stringify({
      project_id: projectId, project_revision: result.revision, exported_at: new Date().toISOString(),
      validation_and_board_issues: result.issues, warning_disposition: disposition.trim() || null,
      release_eligible: result.gerber.release_eligible,
    }, null, 2) };
    downloadBlob(filesZip(files), `${output}-gerber.zip`);
    setChecked(null); setSubmitted(true); setNotice(uiText('✓ 製造リリース提出OK · Gerber・ドリル・製造仕様書・検査報告書をZIPで出力しました。', 'Ready for submission · Exported Gerber, drill files, requirements and inspection reports.'));
  }
  async function checkAndExport() {
    setChecked(null); setIssues([]); setBlockers([]); setDisposition('');
    const before = await revision();
    const validation = await json<{ report: { issues: Issue[] } }>('/validation');
    const board = await json<{ report: { issues: Issue[] } }>('/board/design-check');
    const combined = distinctIssues([...validation.report.issues, ...board.report.issues]);
    setIssues(combined);
    const errors = combined.filter(issue => issue.severity?.toLowerCase() === 'error');
    if (errors.length) {
      setBlockers(errors);
      throw new Error(uiText(`検証エラーが${errors.length}件あります。修正後に再実行してください。`, `${errors.length} verification error(s) found. Fix them and run again.`));
    }
    // Never use preview=true: the server enforces the full fabrication gate.
    const gerber = await json<Gerber>('/export/gerber');
    if (!gerber.release_eligible || (gerber.blocking_issues ?? []).length) {
      setBlockers(gerber.blocking_issues ?? []);
      setIssues(distinctIssues([...combined, ...(gerber.blocking_issues ?? [])]));
      throw new Error(uiText('製造出力の条件を満たしていません。', 'Manufacturing export requirements are not met.'));
    }
    if (!gerber.submission_files?.['board-inspection.json'] || !gerber.submission_files['fabrication-requirements.md']) {
      throw new Error(uiText('提出用仕様書と検査報告書がありません。APIを更新してください。', 'Missing submission documents. Update the API.'));
    }
    const report = JSON.parse(gerber.submission_files['board-inspection.json']);
    if (report.revision !== before || report.project !== projectId || report.status !== 'ready_for_submission') {
      throw new Error(uiText('検査報告書と対象設計が一致しません。再実行してください。', 'Inspection report does not match the design. Please run again.'));
    }
    const result = { gerber, revision: before, issues: combined };
    if (await revision() !== before) throw new Error(uiText('検証中に設計が変更されました。再実行してください。', 'The design changed during verification. Please run again.'));
    if (combined.some(issue => issue.severity?.toLowerCase() === 'warning')) setChecked(result);
    else await save(result);
  }
  return <WorkspaceDialog title={uiText('製造出力', 'Manufacturing Export')} onClose={onClose} busy={busy}>
    <div className="pcb-manufacturing">
      <p>{uiText('現在の編集を保存し、プロジェクト検証・基板チェック・製造出力チェックを通過したデータを出力します。', 'Saves current edits and exports data that passes project validation, board check, and fabrication gate checks.')}</p>
      <button className="ws-primary" disabled={busy} onClick={() => void run(checkAndExport)}>{busy ? uiText('保存・検証・出力中…', 'Saving, verifying, exporting…') : uiText('DRC・DFMを実行して製造提出ZIPを出力', 'Run DRC and DFM & Export Submission ZIP')}</button>
      <div className="pcb-manufacturing-actions">
        <button className="ws-secondary" disabled={busy} onClick={() => void run(async () => {
          const response = await fetch(`${base}/export/bom`);
          if (!response.ok) throw await apiError(response);
          downloadBlob(await response.blob(), `${output}-bom.csv`); setNotice(uiText('BOMを出力しました。', 'Exported BOM.'));
        })}>{uiText('BOM（CSV）', 'BOM (CSV)')}</button>
        <button className="ws-secondary" disabled={busy} onClick={() => void run(async () => {
          const data = await json<{ content: string }>('/export/placement');
          downloadBlob(new Blob([data.content], { type: 'text/csv;charset=utf-8' }), `${output}-placement.csv`); setNotice(uiText('部品配置を出力しました。', 'Exported placement CSV.'));
        })}>{uiText('部品配置（CSV）', 'Placement (CSV)')}</button>
      </div>
      <p className="ws-help">{uiText('実装業者の部品選定・回転角規約に合わせて確認してください。', 'Verify against your assembly house’s component selection and rotation conventions.')}</p>
      {error && <div className="ws-alert" role="alert">{error}</div>}
      {notice && <p role="status" className={submitted ? 'pcb-submission-ok' : undefined}>{notice}</p>}
      {(checked || blockers.length > 0) && <strong role="status">
        {checked || blockers.every(i => ['MFG_HDI_STACKUP_REQUIRED','DFM_CHECKS_DISABLED'].includes(i.code))
          ? uiText('設計確認待ち', 'Design review needed') : uiText('要修正', 'Changes required')}
      </strong>}
      {blockers.length > 0 && <section className="pcb-manufacturing-blockers" aria-label={uiText('出力を止めている項目', 'Blocking items')}>
        <h3>{uiText(`出力を止めている項目（${blockers.length}件）`, `Blocking items (${blockers.length})`)}</h3>
        <p>{uiText('検査上は「警告」でも、部品の重なりや未確認の製造工程は修正・確認が必要です。', 'Even when listed as "Warning" during checks, component overlaps or unconfirmed fabrication processes must be fixed or confirmed.')}</p>
        {[...new Set(blockers.map(issue => issue.code))].map(code => {
          const group = blockers.filter(issue => issue.code === code);
          const guidance = blockerGuidance[code];
          return <details key={code} open={group.length <= 4}>
            <summary>{guidance ? (language === 'ja' ? guidance.title : guidance.titleEn) : drcCodeMeta(code,language).label}{uiText(`：${group.length}件`, `: ${group.length}`)}</summary>
            {guidance && <p>{language === 'ja' ? guidance.action : guidance.actionEn}</p>}
            <ul className="pcb-manufacturing-issues">{group.map((issue, i) => <li key={i}>
              <p>{diagnosticMessage(issue, language)}</p>
              {issue.location?.via_id && <p>{uiText('ビア:', 'Via:')} <code>{issue.location.via_id}</code>{issue.detail?.collision?.other?.pad && uiText(` ／ パッド: ${issue.detail.collision.other.pad}`, ` / Pad: ${issue.detail.collision.other.pad}`)}</p>}
              {issue.hint && <small>{hint(issue)}</small>}
            </li>)}</ul>
          </details>;
        })}
      </section>}
      {issues.length > 0 && <details open={!blockers.length && issues.length < 20}><summary>{uiText(`すべての検証結果（${issues.length}件）`, `All verification results (${issues.length})`)}</summary><ul className="pcb-manufacturing-issues">{issues.map((issue, i) => <li key={i}><strong>{diagnosticSeverity(issue.severity,language)} · {drcCodeMeta(issue.code,language).label}</strong><p>{diagnosticMessage(issue, language)}</p>{issue.hint && <small>{hint(issue)}</small>}</li>)}</ul></details>}
      {checked && <div>
        <label>{uiText('警告への対応・許容理由（ZIPの検証記録に含めます）', 'Warning disposition / rationale (included in ZIP validation log)')}<textarea value={disposition} onChange={event => setDisposition(event.target.value)} disabled={busy} /></label>
        <button className="ws-primary" disabled={busy || !disposition.trim()} onClick={() => void run(() => save(checked))}>{uiText('警告への対応を記録してZIPを出力', 'Record Disposition & Export ZIP')}</button>
      </div>}
    </div>
  </WorkspaceDialog>;
}
