import { useErrorText } from '../common/language';
import { useText } from '../common/language';
import { useLabel } from '../common/labels';
import { useEffect, useMemo, useRef, useState } from 'react';
import { cloudCall } from '../local/cloudWorkspace';
import { officialBytes, validStep } from '../pcb/rendering/officialStep';
import type { Source } from './managedCatalog';
import { modelsFor, previewBytes, type LibraryModel } from './modelCatalog';

export function ModelBrowser({ source, connected = false }: { source: Source; connected?: boolean }) {
  const labelText = useLabel();
  const describeError = useErrorText();
  const t = useText();
  const [models, setModels] = useState<LibraryModel[]>();
  const [error, setError] = useState('');
  const [retry, setRetry] = useState(0);
  const [query, setQuery] = useState('');
  const [key, setKey] = useState('');
  const [limit, setLimit] = useState(80);
  const [syncing, setSyncing] = useState(false);
  const [syncNote, setSyncNote] = useState('');
  const canSyncDesktop = !source.hosted && connected;
  async function syncFromCloud() {
    setSyncing(true);
    setSyncNote('');
    setError('');
    try {
      const res = await cloudCall<{ imported: number; skipped: number; up_to_date: number; total: number }>(
        'model-sync-from-cloud',
      );
      setSyncNote(
        res.imported > 0
          ? t(`クラウド共有モデル ${res.imported} 件を取り込みました（全 ${res.total} 件）`, `Imported ${res.imported} of ${res.total} shared models.`)
          : t(`最新の状態です（共有モデル ${res.total} 件）`, `All ${res.total} shared models are up to date.`),
      );
      setRetry((n) => n + 1);
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    } finally {
      setSyncing(false);
    }
  }
  useEffect(() => {
    let live = true;
    setError('');
    modelsFor(source)
      .then((rows) => {
        if (live) setModels(rows);
      })
      .catch((e) => {
        if (live) setError(String(e));
      });
    return () => {
      live = false;
    };
  }, [source, retry]);
  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (
      models?.filter(
        (m) => !q || [m.path, m.origin, ...m.footprints].some((s) => s.toLowerCase().includes(q)),
      ) ?? []
    );
  }, [models, query]);
  const current = visible.find((m) => m.key === key) || visible[0];
  if (error)
    return (
      <p role="alert">
        {describeError(error)} <button onClick={() => setRetry((n) => n + 1)}>{labelText('reload')}</button>
      </p>
    );
  if (!models) return <p role="status">{labelText('loadingModels')}</p>;
  return (
    <div className="lm-browser lm-model-browser">
      <div className="lm-list">
        <label className="lm-search">
          <input
            type="search"
            aria-label={labelText('searchModels')}
            value={query}
            placeholder={labelText('searchByModelOrFootprint')}
            onChange={(e) => {
              setQuery(e.target.value);
              setLimit(80);
            }}
          />
        </label>
        <small>{visible.length.toLocaleString()} {labelText('results')}</small>
        {canSyncDesktop && source.place === 'pc' && (
          <div className="lm-model-sync">
            <button type="button" disabled={syncing} onClick={() => void syncFromCloud()}>
              {syncing ? labelText('uiSyncing') : labelText('uiSyncSharedModels')}
            </button>
            {syncNote && <small role="status">{syncNote}</small>}
          </div>
        )}
        <ul>
          {visible.slice(0, limit).map((model) => (
            <li key={model.key}>
              <button aria-pressed={model.key === current?.key} onClick={() => setKey(model.key)}>
                <span>
                  {model.path.split('/').pop()}
                  <small>{model.origin}</small>
                </span>
              </button>
            </li>
          ))}
        </ul>
        {visible.length > limit && <button onClick={() => setLimit((n) => n + 80)}>{labelText('showMore')}</button>}
        {!visible.length && (
          <p>{query ? labelText('uiNoMatching3DModels') : labelText('uiNoModelsAtThisLocation')}</p>
        )}
      </div>
      <section className="lm-detail" aria-label={labelText('modelDetails')}>
        {current && (
          <ModelDetail
            key={current.key}
            model={current}
            source={source}
            canSyncDesktop={canSyncDesktop}
            onChanged={() => setRetry((n) => n + 1)}
          />
        )}
      </section>
    </div>
  );
}

function ModelDetail({
  model,
  source,
  canSyncDesktop,
  onChanged,
}: {
  model: LibraryModel;
  source: Source;
  canSyncDesktop: boolean;
  onChanged: () => void;
}) {
  const labelText = useLabel();
  const describeError = useErrorText();
  const t = useText();
  const host = useRef<HTMLDivElement>(null);
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<'available' | 'missing' | 'unknown'>();
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [shareBusy, setShareBusy] = useState(false);
  const [shareNote, setShareNote] = useState('');
  const pin = validStep(model.pin) ? model.pin : undefined;
  async function publishToCloud() {
    if (!model.contribution_id) return;
    setShareBusy(true);
    setShareNote('');
    setError('');
    try {
      const res = await cloudCall<{ contribution_id: string; footprint_name: string; revision: number }>(
        'model-publish',
        model.contribution_id,
      );
      setShareNote(t(`クラウド共有ライブラリーへ公開しました（Rev.${res.revision}）`, `Published revision ${res.revision} to the shared cloud library.`));
      onChanged();
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    } finally {
      setShareBusy(false);
    }
  }
  async function pullToLocal() {
    if (!model.contribution_id) return;
    setShareBusy(true);
    setShareNote('');
    setError('');
    try {
      const res = await cloudCall<{ imported: number; skipped: number; up_to_date: number }>(
        'model-sync-from-cloud',
        model.contribution_id,
      );
      setShareNote(
        res.imported > 0
          ? labelText('uiImportedLocallyFor3DPreviewAnd')
          : res.skipped > 0
            ? labelText('uiSkippedToPreserveYourLocalModel')
            : labelText('uiAlreadyUpToDate'),
      );
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    } finally {
      setShareBusy(false);
    }
  }
  useEffect(() => {
    let live = true;
    if (pin)
      officialBytes(pin, false)
        .then((bytes) => {
          if (live) setState(bytes ? 'available' : 'missing');
        })
        .catch(() => {
          if (live) setState('unknown');
        });
    return () => {
      live = false;
    };
  }, [pin]);
  useEffect(() => {
    if (!attempt) return;
    const controller = new AbortController();
    (async () => {
      setBusy(true);
      setError('');
      const bytes = await previewBytes(model, source);
      if (!bytes) throw new Error(labelText('uiCouldNotDownloadTheModelFile'));
      const { drawStep } = await import('./modelPreview');
      if (!controller.signal.aborted && host.current) {
        await drawStep(host.current, bytes, controller.signal);
        if (!controller.signal.aborted && pin) setState('available');
      }
    })()
      .catch((e) => {
        if (!controller.signal.aborted) setError(String(e));
      })
      .finally(() => {
        if (!controller.signal.aborted) setBusy(false);
      });
    return () => controller.abort();
  }, [attempt, model, source, pin]);
  return (
    <>
      <h2>{model.path.split('/').pop()}</h2>
      <code>{model.path}</code>
      <dl>
        <dt>{labelText('provider')}</dt>
        <dd>{model.origin}</dd>
        <dt>{labelText('status')}</dt>
        <dd>{pin ? state === 'available' ? labelText('uiAvailableOnThisDevice') : state === 'missing' ? labelText('uiOfficialModelAvailableForDownload') : state === 'unknown' ? labelText('uiCannotCheckLocalAvailability') : labelText('uiChecking') : model.asset ? labelText('uiRegistered') : labelText('uiReferenceOnly')}</dd>
        {model.license && (
          <>
            <dt>{labelText('license')}</dt>
            <dd>{model.license}</dd>
          </>
        )}
        {model.attribution && (
          <>
            <dt>{labelText('source')}</dt>
            <dd>{model.attribution}</dd>
          </>
        )}
        <dt>{labelText('compatibleFootprints')}</dt>
        <dd>{model.footprints.join('、')}</dd>
      </dl>
      <div className="lm-model-actions">
        {(pin || model.asset) && (
          <button disabled={busy} onClick={() => setAttempt((n) => n + 1)}>
            {busy
              ? labelText('uiDisplaying')
              : pin && state !== 'available'
                ? labelText('uiDownloadAndViewOfficialSTEP')
                : labelText('uiShow3DGeometry')}
          </button>
        )}
        {canSyncDesktop && source.place === 'pc' && model.contribution_id && model.sync_origin !== 'cloud' && (
          <button type="button" disabled={shareBusy} onClick={() => void publishToCloud()}>
            {shareBusy ? labelText('uiPublishing') : labelText('uiPublishToCloud')}
          </button>
        )}
        {canSyncDesktop && source.place === 'server' && model.contribution_id && (
          <button type="button" disabled={shareBusy} onClick={() => void pullToLocal()}>
            {shareBusy ? labelText('uiImporting') : labelText('uiImportToThisComputer')}
          </button>
        )}
      </div>
      {shareNote && <p role="status">{shareNote}</p>}
      {error && <p role="alert">{describeError(error)}</p>}
      <div ref={host} className="lm-step-preview" aria-label={labelText('modelGeometry')} />
    </>
  );
}
