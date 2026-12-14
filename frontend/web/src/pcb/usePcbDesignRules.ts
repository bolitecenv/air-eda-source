import type { Profile, Stackup } from './fabrication';
import { useCallback, useEffect, useRef, useState } from 'react';

/**
 * Project design rules. Every length is in canvas units (10 units = 1 mm), the
 * same unit the board model stores. The `min_*` values are what DRC and the
 * changeset validator enforce; the `default_*` values are the geometry the
 * editor reaches for when it creates a new trace, via, or pour.
 */
export type ViaInPadPlan = 'unspecified' | 'copper_filled_planarized' | 'epoxy_filled_capped' | 'both';

type FabricationPatch = { fabrication_profile?: Profile; physical_stackup?: Stackup };
export type DesignRulesConfig = FabricationPatch & {
  layer_count?: number;
  via_in_pad_plan?: ViaInPadPlan;
  hdi_enig_requirements?: boolean;
  via_in_pad_tolerance_mm?: number;
  jlcdfm_assembly_checks?: boolean;
  dfm_process_approvals?: Array<{
    geometry_key: string;
    process: 'epoxy_filled_capped' | 'copper_filled_planarized';
    evidence: string;
    reviewed_by: string;
  }>;
  dfm_owner_process_acceptances?: Array<{
    geometry_key: string;
    process: 'epoxy_filled_capped' | 'copper_filled_planarized';
    reason: string;
    accepted_by: string;
  }>;
  preset: string;
  hdi_steps?: number;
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

export type PcbDesignRules = {
  config: DesignRulesConfig | null;
  loading: boolean;
  error: string | null;
  saveProfile: (patch: FabricationPatch) => Promise<boolean>;
  applyPreset: (preset: string) => void;
  updateField: (field: keyof DesignRulesConfig, value: number | boolean | ViaInPadPlan) => void;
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

  const updateField = useCallback((field: keyof DesignRulesConfig, value: number | boolean | ViaInPadPlan) => {
    const current = configRef.current;
    if (!current) return;
    const sequence = ++patchSequenceRef.current;
    setLoading(true);
    fetch(`/api/v1/projects/${projectId}/design-rules-config`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      // PATCH-like PUT: the server merges this intent into the last persisted
      // configuration and validates that full result atomically.
      body: JSON.stringify(['jlcdfm_assembly_checks','via_in_pad_plan','hdi_enig_requirements','via_in_pad_tolerance_mm'].includes(field) ? { [field]: value } : { preset: 'Custom', [field]: value }),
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

  const saveProfile = useCallback(async (patch: FabricationPatch) => {
    setLoading(true);
    try {
      const r = await fetch(`/api/v1/projects/${projectId}/design-rules-config`, {
        method:'PUT', headers:{'Content-Type':'application/json'}, body:JSON.stringify(patch),
      });
      if (!r.ok) throw await designRulesError(r);
      const next: DesignRulesConfig = await r.json();
      if (!next.fabrication_profile) throw new Error('Update the AIR-EDA API for manufacturing profiles.');
      setConfig(next); setError(null);
      return true;
    } catch(e) {
      setError(e instanceof Error ? e.message : String(e));
      return false;
    } finally { setLoading(false); }
  }, [projectId, setConfig]);

  return { config, loading, error, applyPreset, updateField, saveProfile };
}

function wildcardMatch(pattern: string, text: string): boolean {
  let pi = 0;
  let ti = 0;
  let star: [number, number] | null = null;
  while (ti < text.length) {
    if (pi < pattern.length && (pattern[pi] === '?' || pattern[pi] === text[ti])) {
      pi += 1;
      ti += 1;
    } else if (pi < pattern.length && pattern[pi] === '*') {
      star = [pi, ti];
      pi += 1;
    } else if (star) {
      pi = star[0] + 1;
      ti = star[1] + 1;
      star = [star[0], ti];
    } else {
      return false;
    }
  }
  while (pi < pattern.length && pattern[pi] === '*') pi += 1;
  return pi === pattern.length;
}

/** Resolve effective track-to-copper clearance (canvas units) for a net,
 * matching backend net-class precedence and never going below `min_clearance`. */
export function resolveRouteClearance(
  config: DesignRulesConfig | null | undefined,
  netName?: string | null,
): number {
  const base = config && Number.isFinite(config.min_clearance) && config.min_clearance > 0
    ? config.min_clearance
    : 0;
  if (!config?.net_classes?.length) return base;

  const matched: NonNullable<DesignRulesConfig['net_classes']> = [];
  if (netName) {
    for (const assignment of config.net_class_assignments ?? []) {
      if (!wildcardMatch(assignment.pattern, netName)) continue;
      const netClass = config.net_classes.find((c) => c.name === assignment.net_class);
      if (netClass && !matched.some((existing) => existing.name === netClass.name)) {
        matched.push(netClass);
      }
    }
    matched.sort((a, b) => (a.priority ?? 0) - (b.priority ?? 0));
  }
  const fallback = config.net_classes.find((c) => c.name === 'Default');
  if (fallback && !matched.some((existing) => existing.name === fallback.name)) {
    matched.push(fallback);
  }
  for (const netClass of matched) {
    if (typeof netClass.clearance === 'number' && Number.isFinite(netClass.clearance) && netClass.clearance > 0) {
      return Math.max(base, netClass.clearance);
    }
  }
  return base;
}
