import { originLabel, familyLabel } from './managedCatalog';
import { useText } from '../common/language';
import { useErrorText } from '../common/language';
import { useLabel } from '../common/labels';
import { useEffect, useMemo, useState } from 'react';
import { WorkspaceIcon as Icon } from '../project/WorkspaceIcon';
import { workspaceApi } from '../project/workspaceApi';
import { useRegistryDownload } from '../local/registryDownloads';
import { KiCadLibraries } from '../local/KiCadLibraries';
import { invalidateComponentIndex, invalidateFootprintIndex } from '../common/libraryCatalog';
import { ModelBrowser } from './ModelBrowser';
import { LibraryGeometry } from './LibraryGeometry';
import {
  catalog,
  collect,
  definition,
  review,
  rowKey,
  type Definition,
  type Item,
  type Place,
  type Review,
  type Row,
  type Source,
} from './managedCatalog';
import { SharedParts, SharePart } from './SharedParts';
import './library-manager.css';

type Data = Awaited<ReturnType<typeof catalog>>;
type Plan = { records: Item[]; result: Review };
const local: Source = { place: 'pc', hosted: false };
const message = (e: unknown) =>
  e instanceof Error ? e.message.replace(/^Error invoking remote method '[^']+': Error: /, '') : String(e);
const placeName = (t: ReturnType<typeof useLabel>) => ({ pc: t('thisComputer'), server: t('serverLibrary'), project: t('inProject') });
const kindName = (t: ReturnType<typeof useLabel>) => ({ symbol: t('symbol'), footprint: t('footprint') });

export function LibraryManager({
  hosted = false,
  desktop = false,
  connected = false,
  connect,
}: {
  hosted?: boolean;
  desktop?: boolean;
  connected?: boolean;
  connect?: () => void;
}) {
  const labelText = useLabel();
  const describeError = useErrorText();
  const [kind, setKind] = useState<'symbol' | 'footprint' | 'model'>('symbol');
  const [place, setPlace] = useState<Place>(hosted ? 'server' : 'pc');
  const [project, setProject] = useState('');
  const [projects, setProjects] = useState<{ id: string; name: string }[]>([]);
  const [error, setError] = useState('');
  const [shared, setShared] = useState<''|'team'|'public'>('');
  const bulk = useRegistryDownload();
  const [revision, setRevision] = useState(0);
  const catalogRevision = place === 'pc' ? revision + bulk.revision : revision;
  const [openedFamily, setOpenedFamily] = useState('');
  useEffect(() => {
    if (place !== 'project') return;
    let live = true;
    workspaceApi<{ id: string; name: string }[]>('/api/v1/projects')
      .then((rows) => {
        if (live) {
          setProjects(rows);
          setProject((p) => (rows.some((r) => r.id === p) ? p : rows[0]?.id || ''));
        }
      })
      .catch((e) => {
        if (live) setError(message(e));
      });
    return () => {
      live = false;
    };
  }, [place]);
  const source = useMemo(() => ({ place, hosted, project }), [place, hosted, project]);
  return (
    <section className="lm" aria-label={labelText('libraryManager')}>
      <div className="lm-nav">
        <div className="lm-tabs" aria-label={labelText('libraryLocation')}>
          {(hosted
            ? (['server','project'] as const)
            : desktop
              ? (['pc', 'server', 'project'] as const)
              : (['pc', 'project'] as const)
          ).map((p) => (
            <button
              key={p}
              aria-pressed={!shared && place === p}
              onClick={() => {
                setShared('');
                setPlace(p);
                setError('');
                setOpenedFamily('');
              }}
            >
              <Icon name={p === 'server' ? 'globe' : p === 'pc' ? 'folder' : 'board'} size={16} />
              {placeName(labelText)[p]}
            </button>
          ))}
          {(hosted || desktop && connected) && (['team','public'] as const).map(tab =>
            <button key={tab} aria-pressed={shared===tab} onClick={()=>{setShared(tab);}}>
              <Icon name={tab==='team'?'team':'globe'} size={16}/>{tab==='team'?labelText('uiTeamLibrary'):labelText('uiPublicLibrary')}
            </button>)}
        </div>
        {!shared && (
          <div className="lm-tabs lm-kinds" role="group" aria-label={labelText('libraryType')}>
            {(['symbol', 'footprint', 'model'] as const).map((k) => (
              <button
                key={k}
                aria-pressed={kind === k}
                onClick={() => {
                  setKind(k);
                  setOpenedFamily('');
                }}
              >
                {k === 'model' ? labelText('ui3DModels') : kindName(labelText)[k]}
              </button>
            ))}
          </div>
        )}
      </div>
      {shared && (hosted || connected) ? <SharedParts key={shared} pc={!hosted} publicCatalog={shared==='public'}/> : <>
      {place === 'pc' && (
        <KiCadLibraries
          onInstalled={(f, type) => {
            setKind(type);
            setOpenedFamily(f);
            setRevision((n) => n + 1);
          }}
        />
      )}
      {place === 'project' && (
        <label className="lm-project">
          {labelText('project')}{' '}
          <select value={project} onChange={(e) => setProject(e.target.value)}>
            {!projects.length && <option value="">{labelText('noProjects')}</option>}
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name || p.id}
              </option>
            ))}
          </select>
        </label>
      )}
      {place === 'server' && desktop && !connected && (
        <button className="lm-connect" onClick={connect}>
          {labelText('signIn')}
        </button>
      )}
      {error && <p role="alert">{describeError(error)}</p>}
      {kind === 'model' ? (
        <ModelBrowser
          key={[place, project, connected, catalogRevision].join('/')}
          source={source}
          connected={desktop && connected}
        />
      ) : (
        <CatalogBrowser
          canShare={hosted || desktop && connected}
          kind={kind}
          key={[place, project, connected, catalogRevision, kind].join('/')}
          source={source}
          initialFamily={openedFamily}
        />
      )}</>}
    </section>
  );
}

function CatalogBrowser({
  canShare, source,
  initialFamily,
  kind,
}: {
  source: Source;
  initialFamily: string;
  kind: Row['kind'];
  canShare: boolean;
}) {
  const labelText = useLabel();
  const describeError = useErrorText();
  const [data, setData] = useState<Data>();
  const [error, setError] = useState('');
  const [refresh, setRefresh] = useState(0);
  const [family, setFamily] = useState(initialFamily);
  const [query, setQuery] = useState('');
  const [selected, setSelected] = useState('');
  const [limit, setLimit] = useState(80);
  const [batch, setBatch] = useState(false);
  useEffect(() => {
    let live = true;
    setError('');
    setData(undefined);
    catalog(source)
      .then((result) => {
        if (live) setData(result);
      })
      .catch((e) => {
        if (live) setError(message(e));
      });
    return () => {
      live = false;
    };
  }, [source, refresh]);
  const rows = useMemo(
    () =>
      (data?.rows || []).slice().sort((a, b) => a.name.localeCompare(b.name) || a.kind.localeCompare(b.kind)),
    [data],
  );
  const typedRows = useMemo(() => rows.filter((r) => r.kind === kind), [rows, kind]);
  const families = useMemo(() => {
    const groups = new Map<string, number>();
    for (const row of typedRows) groups.set(row.family, (groups.get(row.family) ?? 0) + 1);
    return [...groups].sort(([a], [b]) => a.localeCompare(b, 'ja'));
  }, [typedRows]);
  const activeFamily = families.some(([name]) => name === family) ? family : '';
  const group = useMemo(
    () => (activeFamily ? typedRows.filter((r) => r.family === activeFamily) : typedRows),
    [typedRows, activeFamily],
  );
  const t = useText();
  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return q
      ? group.filter((r) =>
          [r.id, r.name, r.origin, originLabel(r.origin, t), r.family, familyLabel(r.family, t), r.footprint].some((v) => v?.toLowerCase().includes(q)),
        )
      : group;
  }, [group, query, t]);
  const current = visible.find((r) => rowKey(r) === selected) || visible[0];
  function selectFamily(f: string) {
    setFamily(f);
    setSelected('');
    setLimit(80);
    setBatch(false);
  }
  if (error && !data)
    return (
      <div role="alert" className="lm-feedback">
        {describeError(error)} <button onClick={() => setRefresh((n) => n + 1)}>{labelText('reload')}</button>
      </div>
    );
  if (!data) return <p role="status">{labelText('loadingLibraries')}</p>;
  return (
    <div className="lm-browser">
      <aside className="lm-families" aria-label={labelText('libraryList')}>
        <h2>
          {labelText('library')} <span>{families.length}</span>
        </h2>
        <button aria-pressed={!activeFamily} onClick={() => selectFamily('')}>
          {labelText(kind === 'symbol' ? 'allSymbols' : 'allFootprints')} <b>{typedRows.length}</b>
        </button>
        {families.map(([f, n]) => (
          <button key={f} aria-pressed={family === f} onClick={() => selectFamily(f)}>
            <span>
              {familyLabel(f, t)}
              <small>
                {n} {kindName(labelText)[kind]}
              </small>
            </span>
          </button>
        ))}
      </aside>
      <div className="lm-list">
        <div className="lm-list-head">
          <h2>{familyLabel(activeFamily, t) || labelText(kind === 'symbol' ? 'allSymbols' : 'allFootprints')}</h2>
          {activeFamily && source.place !== 'pc' && !source.hosted && (
            <button onClick={() => setBatch(true)}>{labelText('seriesToThisComputer')}</button>
          )}
        </div>
        <label className="lm-search">
          <Icon name="search" size={16} />
          <input
            aria-label={labelText('searchParts')}
            type="search"
            placeholder={labelText('searchByNamePartID')}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setBatch(false);
              setLimit(80);
            }}
          />
        </label>
        <small>{visible.length.toLocaleString()} {labelText('results')}</small>
        <ul>
          {visible.slice(0, limit).map((r) => (
            <li key={rowKey(r)}>
              <button
                aria-pressed={!!current && rowKey(current) === rowKey(r)}
                onClick={() => {
                  setSelected(rowKey(r));
                  setBatch(false);
                }}
              >
                <Icon name={r.kind === 'symbol' ? 'symbol' : 'footprint'} size={18} />
                <span>
                  {r.name}
                  <small>
                    {kindName(labelText)[r.kind]} · {originLabel(r.origin, t)}
                  </small>
                </span>
              </button>
            </li>
          ))}
        </ul>
        {visible.length > limit && <button onClick={() => setLimit((n) => n + 80)}>{labelText('showMore')}</button>}
        {!visible.length && (
          <p>{query ? labelText('uiNoMatchingParts') : labelText('uiNoPartsAtThisLocation')}</p>
        )}
      </div>
      <section className="lm-detail" aria-label={labelText('partDetails')}>
        {batch && activeFamily ? (
          <ImportReview
            key={'batch' + activeFamily + kind}
            source={source}
            rows={rows.filter((r) => r.family === activeFamily)}
            data={data}
            onClose={() => setBatch(false)}
          />
        ) : (
          current && <PartDetail canShare={canShare} key={rowKey(current)} row={current} source={source} data={data} />
        )}
      </section>
    </div>
  );
}

function PartDetail({ row, source, data, canShare }: { canShare: boolean; row: Row; source: Source; data: Data }) {
  const t = useText();
  const labelText = useLabel();
  const describeError = useErrorText();
  const [details, setDetails] = useState<{ record: Definition; fp?: Definition; missing?: string }>();
  const [error, setError] = useState('');

  useEffect(() => {
    let live = true;
    (async () => {
      const record = await definition(source, row.kind, row.id, data.pinned);
      let fp: Definition | undefined, missing: string | undefined;
      if (row.kind === 'footprint') fp = record;
      else if (record.footprint?.name)
        try {
          fp = await definition(source, 'footprint', record.footprint.name, data.pinned);
        } catch (e) {
          missing = message(e);
        }
      if (live) setDetails({ record, fp, missing });
    })().catch((e) => {
      if (live) setError(message(e));
    });
    return () => {
      live = false;
    };
  }, [source, row, data]);
  if (error) return <p role="alert">{describeError(error)}</p>;
  if (!details) return <p role="status">{labelText('loadingPartDetails')}</p>;
  const { record, fp, missing } = details;
  return (
    <>
      <small>
        {familyLabel(row.family, t)} / {kindName(labelText)[row.kind]}
      </small>
      <h2>{row.name}</h2>
      <div className="lm-copy-row">
        <code title={row.id}>{row.id}</code>
        <button
          type="button"
          className="lm-copy-btn"
          onClick={() => { void navigator.clipboard?.writeText(row.id); }}
          title={labelText('copyID')}
        >
          {labelText('copy')}
        </button>
      </div>
      <LibraryGeometry symbol={row.kind === 'symbol' ? record : undefined} fp={fp} hosted={source.hosted} />
      {missing && <p role="alert">{labelText('couldNotLoadCompatibleFootprints')}{missing}</p>}
      <dl>
        <dt>{labelText('location')}</dt>
        <dd>{placeName(labelText)[source.place]}</dd>
        <dt>{labelText('originalSource')}</dt>
        <dd>{record.attribution?.source || record.symbol?.source || labelText('uiSourceNotSpecified')}</dd>
        {record.distribution?.repository === 'bolitecenv/air-eda-libraries' && (
          <><dt>{labelText('distributor')}</dt><dd>air-eda-libraries {record.distribution.version}</dd></>
        )}
        {record.attribution?.license && (
          <>
            <dt>{labelText('license')}</dt>
            <dd>{record.attribution.license}</dd>
          </>
        )}
        {row.kind === 'symbol' && (
          <>
            <dt>{labelText('footprint')}</dt>
            <dd className="lm-fp-value">
              {record.footprint?.name ? (
                <span className="lm-copy-row">
                  <code title={record.footprint.name}>{record.footprint.name}</code>
                  <button
                    type="button"
                    className="lm-copy-btn"
                    onClick={() => { void navigator.clipboard?.writeText(record.footprint!.name); }}
                    title={labelText('copyFootprintName')}
                  >
                    {labelText('copy')}
                  </button>
                </span>
              ) : labelText('uiUnassigned')}
            </dd>
          </>
        )}
      </dl>
      {canShare && row.kind === 'symbol' && fp && <SharePart pc={!source.hosted} component={record} footprint={fp}/>}
      {source.place !== 'pc' && !source.hosted && !missing && (
        <ImportReview
          source={source}
          rows={[row]}
          data={data}
          loaded={[
            { kind: row.kind, id: row.id, record },
            ...(row.kind === 'symbol' && fp
              ? [{ kind: 'footprint' as const, id: record.footprint.name, record: fp }]
              : []),
          ]}
        />
      )}
    </>
  );
}

function ImportReview({
  source,
  rows,
  data,
  onClose,
  loaded,
}: {
  source: Source;
  rows: Row[];
  data: Data;
  onClose?: () => void;
  loaded?: Item[];
}) {
  const labelText = useLabel();
  const describeError = useErrorText();
  const [plan, setPlan] = useState<Plan>();
  const [error, setError] = useState('');
  const [done, setDone] = useState(false);
  const [busy, setBusy] = useState(false);
  const [attempt, setAttempt] = useState(0);
  // The selected rows are a snapshot for this review, including the full family for a batch.
  const [selection] = useState(rows);
  const [provided] = useState(loaded);
  useEffect(() => {
    let live = true;
    setPlan(undefined);
    setError('');
    (async () => {
      const records = provided ?? (await collect(source, selection, data.pinned));
      const result = await review(records, source.place);
      if (live) setPlan({ records, result });
    })().catch((e) => {
      if (live) setError(message(e));
    });
    return () => {
      live = false;
    };
  }, [source, selection, data, attempt, provided]);
  async function apply() {
    if (!plan || busy) return;
    setBusy(true);
    try {
      await review(plan.records, source.place, plan.result.revision);
      invalidateComponentIndex();
      invalidateFootprintIndex();
      setDone(true);
    } catch (e) {
      setError(message(e));
      setPlan(undefined);
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="lm-review">
      <h3>{selection.length > 1 ? labelText('uiImportSeries') : labelText('uiImportDetails')}</h3>
      {error ? (
        <p role="alert">
          {describeError(error)} <button onClick={() => setAttempt((n) => n + 1)}>{labelText('reviewChanges')}</button>
        </p>
      ) : done ? (
        <p role="status">{labelText('savedToThisComputer')}</p>
      ) : plan ? (
        <>
          <ul>
            {plan.result.items.map((r, i) => (
              <li key={rowKey(r)}>
                <strong>{r.status === 'same' ? labelText('uiAlreadyAdded') : r.status === 'new' ? labelText('uiNew') : labelText('uiChanged')}</strong>{' '}
                {r.id}
                {r.status === 'changed' && (
                  <ChangedFields
                    id={r.id}
                    kind={r.kind}
                    incoming={plan.records[i].record}
                    fields={r.fields}
                  />
                )}
              </li>
            ))}
          </ul>
          {plan.result.items.some((r) => r.status !== 'same') && (
            <button className="home-primary" disabled={busy} onClick={apply}>
              {plan.result.items.some((r) => r.status === 'changed')
                ? labelText('uiApplyReviewedChanges')
                : labelText('uiAddToThisComputer')}
            </button>
          )}
        </>
      ) : (
        <p role="status">{labelText('checkingDependenciesAndChanges')}</p>
      )}
      {onClose && (
        <button disabled={busy} onClick={onClose}>
          {labelText('close')}
        </button>
      )}
    </div>
  );
}
function ChangedFields({
  id,
  kind,
  incoming,
  fields,
}: {
  id: string;
  kind: Row['kind'];
  incoming: Definition;
  fields: string[];
}) {
  const labelText = useLabel();
  const describeError = useErrorText();
  const [before, setBefore] = useState<Definition>();
  const [error, setError] = useState('');
  return (
    <details
      onToggle={(e) => {
        if (e.currentTarget.open && !before)
          definition(local, kind, id)
            .then(setBefore)
            .catch((e) => setError(message(e)));
      }}
    >
      <summary>{labelText('changes')} {fields.join(', ')}</summary>
      {error && <p role="alert">{describeError(error)}</p>}
      {before &&
        fields.map((f) => (
          <div key={f}>
            <b>{f}</b>
            <small>{labelText('thisComputer')}</small>
            <pre>{JSON.stringify(before[f], null, 2) ?? labelText('uiNotRegistered')}</pre>
            <small>{labelText('importSource')}</small>
            <pre>{JSON.stringify(incoming[f], null, 2) ?? labelText('uiNotRegistered')}</pre>
          </div>
        ))}
    </details>
  );
}
