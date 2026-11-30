import { useCallback, useEffect, useState } from 'react';

type DesignRuleDto = {
  id: string;
  category: string;
  level: string;
  rule: string;
  why: string;
  example?: string | null;
};

type DesignRulesResponse = {
  version: number;
  summary: string;
  rules: DesignRuleDto[];
  project_rules: string[];
};

type Props = {
  open: boolean;
  projectId: string;
  busy: boolean;
  canEdit: boolean;
  error: string | null;
  onDismissError: () => void;
  onAddRule: (rule: string) => void;
  onClose: () => void;
};

const LEVEL_LABEL: Record<string, string> = {
  must: '必須',
  should: '推奨',
};

/// The project's design rules, opened below the schematic toolbar. House rules come
/// from the backend (/design-rules); project rules are the ones accumulated via
/// `update_constraint`. Both are read-only from here except adding a project
/// rule — which is additive and never drops a house rule.
export function DesignRulesPanel(props: Props) {
  const [data, setData] = useState<DesignRulesResponse | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [rule, setRule] = useState('');
  const [expanded, setExpanded] = useState<Set<string>>(new Set());

  const load = useCallback(async () => {
    try {
      const response = await fetch(`/api/v1/projects/${props.projectId}/design-rules`);
      if (!response.ok) {
        throw new Error(`HTTP ${response.status}`);
      }
      setData((await response.json()) as DesignRulesResponse);
      setLoadError(null);
    } catch (error) {
      setLoadError((error as Error).message);
    }
  }, [props.projectId]);

  useEffect(() => {
    if (props.open) {
      void load();
    }
  }, [props.open, load]);

  if (!props.open) {
    return null;
  }

  const trimmed = rule.trim();
  const canAdd = props.canEdit && !props.busy && trimmed.length > 0;

  const toggle = (id: string) => {
    setExpanded((previous) => {
      const next = new Set(previous);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      return next;
    });
  };

  return (
    <div className="schematic-check-panel schematic-rules-panel project-light" role="region" aria-label="Design rules">
      <header className="schematic-check-header">
        <span className="schematic-check-title">Design Rules</span>
        <button type="button" className="schematic-check-rerun" onClick={() => void load()} disabled={props.busy}>
          再読込
        </button>
        <button
          type="button"
          className="schematic-check-close"
          onClick={props.onClose}
          aria-label="Close design rules"
        >
          ✕
        </button>
      </header>

      <div className="schematic-rules-content">
      {loadError ? <p className="schematic-check-error">{loadError}</p> : null}
      {props.error ? (
        <p className="schematic-check-error" onClick={props.onDismissError} role="alert">
          {props.error}
        </p>
      ) : null}

      {data ? (
        <>
          <p className="schematic-rules-summary">{data.summary}</p>

          <div className="schematic-rules-section-title">プロジェクト固有ルール</div>
          {data.project_rules.length === 0 ? (
            <p className="schematic-check-clean">プロジェクト固有ルールなし</p>
          ) : (
            <ul className="schematic-rules-list">
              {data.project_rules.map((text, index) => (
                <li key={`project-${index}`} className="schematic-rules-project-item">
                  {text}
                </li>
              ))}
            </ul>
          )}
          <div className="schematic-rules-add">
            <input
              value={rule}
              placeholder="ルールを1文で (例: RF部はトップ層に置く)"
              disabled={!props.canEdit || props.busy}
              onChange={(event) => setRule(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter' && canAdd) {
                  props.onAddRule(trimmed);
                  setRule('');
                }
              }}
              aria-label="New project rule"
            />
            <button
              type="button"
              disabled={!canAdd}
              onClick={() => {
                props.onAddRule(trimmed);
                setRule('');
              }}
            >
              追加
            </button>
          </div>

          <div className="schematic-rules-section-title">ハウスルール</div>
          <ul className="schematic-rules-list">
            {data.rules.map((houseRule) => {
              const isExpanded = expanded.has(houseRule.id);
              return (
                <li key={houseRule.id} className="schematic-rules-item">
                  <button
                    type="button"
                    className="schematic-rules-item-head"
                    aria-expanded={isExpanded}
                    onClick={() => toggle(houseRule.id)}
                  >
                    <span className={`schematic-rules-level schematic-rules-level-${houseRule.level}`}>
                      {LEVEL_LABEL[houseRule.level] ?? houseRule.level}
                    </span>
                    <span className="schematic-rules-id">{houseRule.id}</span>
                    <span className="schematic-rules-category">{houseRule.category}</span>
                  </button>
                  {isExpanded ? (
                    <div className="schematic-rules-item-body">
                      <p>{houseRule.rule}</p>
                      <p className="schematic-rules-why">{houseRule.why}</p>
                      {houseRule.example ? <p className="schematic-rules-example">{houseRule.example}</p> : null}
                    </div>
                  ) : null}
                </li>
              );
            })}
          </ul>
        </>
      ) : (
        <p className="schematic-check-clean">ルール読込中…</p>
      )}
      </div>
    </div>
  );
}
