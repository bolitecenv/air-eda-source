import { localized } from '../common/catalog';
import { useText, useLocalizedMessage } from '../common/language';
import { useCallback, useEffect, useRef, useState } from 'react';
import { apiError } from '../common/projectTransfer';
import { runSimulation, SimulationError, stopSimulationEngine } from './simulationClient';
import {
  defaultSettings, processResult, runnableNetlist,
  type CircuitSimulationSettings, type NetlistResult, type ProcessedResult, type SimulationView,
} from './simulationModel';

export type SimulationOutcome = {
  processed: ProcessedResult;
  netlist: NetlistResult;
  settings: CircuitSimulationSettings;
  /// Project revision the netlist was built from.
  revision: string;
  engineMessages: string[];
  elapsedMs: number;
};

const normalise = (settings: CircuitSimulationSettings): CircuitSimulationSettings => ({
  ...defaultSettings(),
  ...settings,
  components: settings.components ?? {},
});

/// Saved setup, live netlist preview for the draft, and runs in the browser.
/// `designKey` changes on every design edit; the preview is rebuilt and a
/// result from an older revision is marked stale rather than kept as current.
export function useCircuitSimulation(projectId: string, open: boolean, designKey: unknown) {
  const uiText = useText();
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}/simulation`;
  const [view, setView] = useState<SimulationView | null>(null);
  const [draft, setDraft] = useState<CircuitSimulationSettings>(defaultSettings);
  const [dirty, setDirty] = useState(false);
  const [preview, setPreview] = useState<{ netlist: NetlistResult; revision: string; nets: string[] } | null>(null);
  const [outcome, setOutcome] = useState<SimulationOutcome | null>(null);
  const [running, setRunning] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useLocalizedMessage();
  const sequence = useRef(0);
  const draftRef = useRef(draft);
  draftRef.current = draft;

  useEffect(() => {
    setView(null); setPreview(null); setOutcome(null); setDirty(false); setError(''); setNotice('');
    setDraft(defaultSettings());
    sequence.current++;
  }, [projectId]);

  const load = useCallback(async () => {
    const token = ++sequence.current;
    const response = await fetch(base);
    if (!response.ok) throw await apiError(response);
    const data = await response.json() as SimulationView;
    if (token !== sequence.current) return;
    setView(data);
    setDraft(normalise(data.settings));
    setDirty(false);
    setPreview({ netlist: data.netlist, revision: data.revision, nets: data.nets });
  }, [base]);

  const refreshPreview = useCallback(async (settings: CircuitSimulationSettings) => {
    const token = ++sequence.current;
    const response = await fetch(`${base}/netlist`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ settings }),
    });
    if (!response.ok) throw await apiError(response);
    const data = await response.json() as SimulationView;
    if (token !== sequence.current) return null;
    const next = { netlist: data.netlist, revision: data.revision, nets: data.nets };
    setPreview(next);
    setView((old) => (old ? { ...old, revision: data.revision, models: data.models } : old));
    return next;
  }, [base]);

  useEffect(() => {
    if (open && !view) void load().catch((e: Error) => setError(e.message));
  }, [open, view, load]);

  // Draft or design changed: rebuild the netlist preview shortly after.
  useEffect(() => {
    if (!open || !view) return;
    const timer = window.setTimeout(() => {
      void refreshPreview(draftRef.current).catch((e: Error) => setError(e.message));
    }, 250);
    return () => window.clearTimeout(timer);
  }, [open, view === null, draft, designKey, refreshPreview]);

  const edit = (next: CircuitSimulationSettings) => {
    setDraft(next);
    setDirty(true);
    setError('');
  };

  async function save() {
    if (!view) return;
    setSaving(true); setError('');
    try {
      const response = await fetch(base, {
        method: 'PUT', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ expected_revision: view.revision, settings: draft }),
      });
      if (response.status === 409) {
        setNotice(localized('simulation.stale'));
        return;
      }
      if (!response.ok) throw await apiError(response);
      const data = await response.json() as SimulationView;
      setView(data);
      setDraft(normalise(data.settings));
      setPreview({ netlist: data.netlist, revision: data.revision, nets: data.nets });
      setDirty(false);
      setNotice(localized('simulation.saved'));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  async function run() {
    setRunning(true); setError(''); setNotice('');
    const settings = draft;
    try {
      // Always netlist the exact draft being run, never a debounced older one.
      const fresh = await refreshPreview(settings);
      if (!fresh) return;
      if (!fresh.netlist.ok) {
        setError(uiText('ui.fix_the_netlist_errors_listed_below_before'));
        return;
      }
      const started = performance.now();
      const run = await runSimulation(runnableNetlist(fresh.netlist, settings.analysis));
      setOutcome({
        processed: processResult(run.result, fresh.netlist, settings.analysis),
        netlist: fresh.netlist,
        settings,
        revision: fresh.revision,
        engineMessages: run.errors,
        elapsedMs: performance.now() - started,
      });
    } catch (e) {
      const detail = e instanceof SimulationError && e.errors.length > 0 ? `\n${e.errors.slice(-5).join('\n')}` : '';
      setError(`${e instanceof Error ? e.message : String(e)}${detail}`);
    } finally {
      setRunning(false);
    }
  }

  function stop() {
    stopSimulationEngine();
    setRunning(false);
  }

  // Stale = the circuit as it is now would netlist differently. Comparing
  // netlists, not project revisions, keeps a result current across moves and
  // other drawing-only edits that leave the electrical circuit unchanged.
  const stale = Boolean(outcome && preview && outcome.netlist.netlist !== preview.netlist.netlist);

  return {
    view, draft, dirty, preview, outcome, stale, running, saving, error, notice,
    edit, save, run, stop, reload: () => load().catch((e: Error) => setError(e.message)),
    clearResult: () => setOutcome(null),
  };
}
