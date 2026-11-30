import { useCallback, useEffect, useRef, useState } from 'react';

/**
 * Project design rules. Every length is in canvas units (10 units = 1 mm), the
 * same unit the board model stores. The `min_*` values are what DRC and the
 * changeset validator enforce; the `default_*` values are the geometry the
 * editor reaches for when it creates a new trace, via, or pour.
 */
export type DesignRulesConfig = {
  jlcdfm_assembly_checks?: boolean;
  dfm_process_approvals?: Array<{
    geometry_key: string;
    process: 'epoxy_filled_capped';
    evidence: string;
    reviewed_by: string;
  }>;
  dfm_owner_process_acceptances?: Array<{
    geometry_key: string;
    process: 'epoxy_filled_capped';
    reason: string;
    accepted_by: string;
  }>;
  preset: string;
  min_clearance: number;
  min_edge_clearance: number;
  min_via_clearance: number;
  min_via_hole_clearance: number;
  min_via_track_clearance: number;
  min_via_pad_clearance: number;
  /// Track to SMD pad. Absent: the project uses `min_clearance`.
  min_pad_track_clearance?: number;
  /// Track to plated through-hole pad. Absent: the SMD pad rule.
  min_pth_track_clearance?: number;
  default_via_diameter: number;
  default_via_drill: number;
  min_via_diameter: number;
  min_via_drill: number;
  min_track_width: number;
  default_track_width: number;
  default_pour_clearance: number;
  // Imported from source CAD (KiCad .kicad_pro / .kicad_dru); absent on
  // native projects. Edited only by re-import, never by the field controls.
  min_hole_clearance?: number;
  min_pth_annular_width?: number;
  net_classes?: Array<{
    name: string;
    priority?: number;
    clearance?: number;
    track_width?: number;
    via_diameter?: number;
    via_drill?: number;
    microvia_diameter?: number;
    microvia_drill?: number;
    diff_pair_width?: number;
    diff_pair_gap?: number;
    diff_pair_via_gap?: number;
  }>;
  net_class_assignments?: Array<{ pattern: string; net_class: string }>;
  via_size_rules?: Array<{
    name: string;
    via_kinds?: Array<'through' | 'blind' | 'buried' | 'micro'>;
    min_diameter?: number;
    min_drill?: number;
    max_drill?: number;
    min_annular_width?: number;
  }>;
};

/**
 * Copper-to-copper gap used before the project's rules have arrived. It is the
 * stock JLCPCB 2-layer `min_clearance` (0.15 mm in canvas units), so the first
 * moments after a load behave like the default project rather than like a board
 * with no rules at all.
 */
export const FALLBACK_MIN_CLEARANCE = 1.5;

export type PcbDesignRules = {
  config: DesignRulesConfig | null;
  loading: boolean;
  error: string | null;
  applyPreset: (preset: string) => void;
  updateField: (field: keyof DesignRulesConfig, value: number | boolean) => void;
};

type DesignRulesViolation = { field: string; code: string; message: string };

async function designRulesError(response: Response): Promise<Error> {
  const body = await response.text();
  try {
    const parsed = JSON.parse(body) as { error?: string; violations?: DesignRulesViolation[] };
    if (parsed.violations?.length) {
      return new Error(parsed.violations.map((violation) => `${violation.field}: ${violation.message}`).join('; '));
    }
    if (parsed.error) return new Error(parsed.error);
  } catch {
    // Fall through to a useful HTTP error below.
  }
  return new Error(`HTTP ${response.status}${body ? `: ${body}` : ''}`);
}

/**
 * The project's design rules, owned by the server. Editing one field submits a
 * patch; the caller adopts only the configuration the server accepted.
 */
export function usePcbDesignRules(projectId: string): PcbDesignRules {
  const [config, setConfigState] = useState<DesignRulesConfig | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The most recent server-accepted configuration, available without waiting
  // for a render. Failed edits must never replace this value optimistically.
  const configRef = useRef<DesignRulesConfig | null>(null);
  const patchSequenceRef = useRef(0);

  const setConfig = useCallback((next: DesignRulesConfig) => {
    configRef.current = next;
    setConfigState(next);
  }, []);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    fetch(`/api/v1/projects/${projectId}/design-rules-config`)
      .then(async (r) => (r.ok ? r.json() : Promise.reject(await designRulesError(r))))
      .then((d: DesignRulesConfig) => {
        if (!cancelled) { setConfig(d); setError(null); }
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      })
      .finally(() => { if (!cancelled) setLoading(false); });
    return () => { cancelled = true; };
  }, [projectId, setConfig]);

  const applyPreset = useCallback((preset: string) => {
    setLoading(true);
    fetch(`/api/v1/projects/${projectId}/design-rules-config/preset`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ preset }),
    })
      .then(async (r) => (r.ok ? r.json() : Promise.reject(await designRulesError(r))))
      .then((d: DesignRulesConfig) => { setConfig(d); setError(null); })
      .catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)))
      .finally(() => setLoading(false));
  }, [projectId, setConfig]);

  const updateField = useCallback((field: keyof DesignRulesConfig, value: number | boolean) => {
    const current = configRef.current;
    if (!current) return;
    const sequence = ++patchSequenceRef.current;
    setLoading(true);
    fetch(`/api/v1/projects/${projectId}/design-rules-config`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      // PATCH-like PUT: the server merges this intent into the last persisted
      // configuration and validates that full result atomically.
      body: JSON.stringify(field === 'jlcdfm_assembly_checks' ? { [field]: value } : { preset: 'Custom', [field]: value }),
    })
      .then(async (r) => (r.ok ? r.json() : Promise.reject(await designRulesError(r))))
      .then((d: DesignRulesConfig) => {
        if (sequence === patchSequenceRef.current) {
          setConfig(d);
          setError(null);
        }
      })
      .catch((e: unknown) => {
        if (sequence === patchSequenceRef.current) setError(e instanceof Error ? e.message : String(e));
      })
      .finally(() => { if (sequence === patchSequenceRef.current) setLoading(false); });
  }, [projectId, setConfig]);

  return { config, loading, error, applyPreset, updateField };
}
