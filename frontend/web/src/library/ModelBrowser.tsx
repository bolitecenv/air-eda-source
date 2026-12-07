import { useEffect, useMemo, useRef, useState } from 'react';
import { officialBytes, validStep } from '../pcb/rendering/officialStep';
import type { Source } from './managedCatalog';
import { modelsFor, previewBytes, type LibraryModel } from './modelCatalog';

export function ModelBrowser({ source }: { source: Source }) {
  const [models, setModels] = useState<LibraryModel[]>();
  const [error, setError] = useState('');
  const [retry, setRetry] = useState(0);
  const [query, setQuery] = useState('');
  const [key, setKey] = useState('');
  const [limit, setLimit] = useState(80);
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
        {error} <button onClick={() => setRetry((n) => n + 1)}>再読み込み</button>
      </p>
    );
  if (!models) return <p role="status">3Dモデルを読み込み中…</p>;
  return (
    <div className="lm-browser lm-model-browser">
      <div className="lm-list">
        <label className="lm-search">
          <input
            type="search"
            aria-label="3Dモデルを検索"
            value={query}
            placeholder="モデル名・フットプリントで検索"
            onChange={(e) => {
              setQuery(e.target.value);
              setLimit(80);
            }}
          />
        </label>
        <small>{visible.length.toLocaleString()} 件</small>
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
        {visible.length > limit && <button onClick={() => setLimit((n) => n + 80)}>続きを表示</button>}
        {!visible.length && (
          <p>{query ? '一致する3Dモデルがありません。' : 'この場所に登録された3Dモデルはありません。'}</p>
        )}
      </div>
      <section className="lm-detail" aria-label="3Dモデルの詳細">
        {current && <ModelDetail key={current.key} model={current} source={source} />}
      </section>
    </div>
  );
}

function ModelDetail({ model, source }: { model: LibraryModel; source: Source }) {
  const host = useRef<HTMLDivElement>(null);
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const pin = validStep(model.pin) ? model.pin : undefined;
  useEffect(() => {
    let live = true;
    if (pin)
      officialBytes(pin, false)
        .then((bytes) => {
          if (live) setState(bytes ? 'この端末で利用可能' : '公式モデルあり · 未取得');
        })
        .catch(() => {
          if (live) setState('端末の取得状態を確認できません');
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
      if (!bytes) throw new Error('モデルの実体を取得できません。');
      const { drawStep } = await import('./modelPreview');
      if (!controller.signal.aborted && host.current) {
        await drawStep(host.current, bytes, controller.signal);
        if (!controller.signal.aborted && pin) setState('この端末で利用可能');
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
        <dt>提供元</dt>
        <dd>{model.origin}</dd>
        <dt>状態</dt>
        <dd>{pin ? state || '確認中…' : model.asset ? '登録済み' : '参照のみ'}</dd>
        {model.license && (
          <>
            <dt>ライセンス</dt>
            <dd>{model.license}</dd>
          </>
        )}
        {model.attribution && (
          <>
            <dt>出典</dt>
            <dd>{model.attribution}</dd>
          </>
        )}
        <dt>対応フットプリント</dt>
        <dd>{model.footprints.join('、')}</dd>
      </dl>
      {(pin || model.asset) && (
        <button disabled={busy} onClick={() => setAttempt((n) => n + 1)}>
          {busy
            ? '表示中…'
            : pin && state !== 'この端末で利用可能'
              ? '公式STEPを取得して表示'
              : '3D形状を表示'}
        </button>
      )}
      {error && <p role="alert">{error}</p>}
      <div ref={host} className="lm-step-preview" aria-label="3D形状" />
    </>
  );
}
