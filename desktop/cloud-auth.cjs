const http = require('node:http');
const { createHash, randomBytes } = require('node:crypto');

async function checked(response) {
  if (!response.ok) {
    const body = await response.json().catch(() => ({}));
    throw Object.assign(new Error(body.error_description || body.error || `HTTP ${response.status}`), {status: response.status});
  }
  return response;
}

const BRAND_MARK_SVG = `<svg class="brand-mark" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="32" height="32" aria-hidden="true">
  <rect x="2" y="2" width="60" height="60" rx="14" fill="var(--chip)"/>
  <g fill="none" stroke="#f4f6ff" stroke-linecap="round" stroke-linejoin="round" stroke-width="3.5">
    <path d="M22 21h17l5 5v17H22z"/>
    <path d="M28 21v-8m9 8v-8m7 16h8m-8 8h8M29 43v8m8-8v8M22 35h-8"/>
  </g>
  <path d="M12 24h7l6 6h8" fill="none" stroke="var(--trace)" stroke-linecap="round" stroke-linejoin="round" stroke-width="3.5"/>
  <circle cx="34" cy="30" r="3" fill="var(--trace)"/>
</svg>`;

const CHECK_ICON_SVG = `<svg viewBox="0 0 24 24" width="28" height="28" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  <path d="M5 13l4.5 4.5L19 7.5"/>
</svg>`;

const CANCEL_ICON_SVG = `<svg viewBox="0 0 24 24" width="26" height="26" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  <path d="M18 6L6 18M6 6l12 12"/>
</svg>`;

function renderCallbackPage(kind) {
  const ok = kind === 'success';
  const invalid = kind === 'invalid';
  const title = ok
    ? 'ログイン完了 — AIR-eda'
    : invalid
      ? '認証リンクが無効です — AIR-eda'
      : 'ログインをキャンセルしました — AIR-eda';
  const badge = ok ? '認証完了' : invalid ? '認証エラー' : 'キャンセル';
  const heading = ok
    ? 'AIR-eda へのログインが完了しました'
    : invalid
      ? 'この認証リクエストは無効です'
      : 'ログインをキャンセルしました';
  const description = ok
    ? 'PC アプリへのアカウント連携が完了しました。AIR-eda に切り替えて、クラウド保存やチーム共有をそのまま利用できます。'
    : invalid
      ? '認証セッションの有効期限が切れているか、すでに使用済みです。AIR-eda PC アプリからもう一度ログインしてください。'
      : 'サインインは中断されました。クラウド機能を使う場合は、AIR-eda PC アプリからもう一度ログインしてください。';
  const hint = ok
    ? 'このブラウザタブは閉じても問題ありません。'
    : 'このタブを閉じてアプリへ戻ってください。';
  const closeShortcut = process.platform === 'darwin' ? '⌘W' : 'Ctrl+W';
  const stateClass = ok ? 'is-ok' : 'is-cancel';

  return `<!doctype html>
<html lang="ja">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="color-scheme" content="light dark">
<title>${title}</title>
<style>
  :root {
    --bg: #f6f8f6;
    --grid: #cdd7d0;
    --glow: rgba(35, 92, 73, 0.11);
    --card: #ffffff;
    --card-border: #d5ddd7;
    --shadow: 0 18px 48px rgba(20, 42, 33, 0.09), 0 2px 6px rgba(20, 42, 33, 0.04);
    --ink: #1d2a25;
    --muted: #52635b;
    --chip: #22533e;
    --trace: #e6b774;
    --accent: #235c49;
    --accent-soft: #e2f0e9;
    --accent-ring: rgba(35, 92, 73, 0.16);
    --warn: #8c5a2b;
    --warn-soft: #f6ede4;
    --warn-ring: rgba(140, 90, 43, 0.16);
    --pill-bg: #f1f4f2;
    --pill-border: #dbe3dd;
    --kbd-bg: #ffffff;
    --kbd-border: #cbd5ce;
  }
  @media (prefers-color-scheme: dark) {
    :root {
      --bg: #181a1c;
      --grid: #2d3134;
      --glow: rgba(228, 173, 131, 0.1);
      --card: #222528;
      --card-border: #363a3e;
      --shadow: 0 24px 60px rgba(0, 0, 0, 0.45), 0 2px 8px rgba(0, 0, 0, 0.25);
      --ink: #f3f2ee;
      --muted: #b6b8b5;
      --chip: #5d4638;
      --trace: #f3c195;
      --accent: #6fd3a7;
      --accent-soft: rgba(111, 211, 167, 0.14);
      --accent-ring: rgba(111, 211, 167, 0.2);
      --warn: #e4ad83;
      --warn-soft: rgba(228, 173, 131, 0.14);
      --warn-ring: rgba(228, 173, 131, 0.2);
      --pill-bg: #1b1e20;
      --pill-border: #34383c;
      --kbd-bg: #2a2e32;
      --kbd-border: #454a4f;
    }
  }
  * { box-sizing: border-box; }
  html, body { height: 100%; margin: 0; }
  body {
    display: grid;
    place-items: center;
    padding: 24px;
    font-family: -apple-system, BlinkMacSystemFont, "Hiragino Sans", "Hiragino Kaku Gothic ProN", "Segoe UI", sans-serif;
    color: var(--ink);
    background-color: var(--bg);
    background-image:
      radial-gradient(640px circle at 50% 24%, var(--glow), transparent 65%),
      radial-gradient(circle, var(--grid) 0.9px, transparent 1px);
    background-size: 100% 100%, 20px 20px;
    -webkit-font-smoothing: antialiased;
  }
  .card {
    width: 100%;
    max-width: 448px;
    background: var(--card);
    border: 1px solid var(--card-border);
    border-radius: 18px;
    box-shadow: var(--shadow);
    padding: 32px 32px 28px;
    text-align: center;
    animation: rise 0.28s cubic-bezier(0.22, 1, 0.36, 1) both;
  }
  @keyframes rise {
    from { opacity: 0; transform: translateY(8px); }
    to { opacity: 1; transform: translateY(0); }
  }
  .brand {
    display: inline-flex;
    align-items: center;
    gap: 9px;
    margin-bottom: 24px;
    font-size: 20px;
    font-weight: 750;
    letter-spacing: -0.055em;
    color: var(--ink);
  }
  .brand span { font-weight: 400; }
  .status-icon {
    width: 58px;
    height: 58px;
    margin: 0 auto 16px;
    border-radius: 50%;
    display: grid;
    place-items: center;
  }
  .is-ok .status-icon {
    background: var(--accent-soft);
    color: var(--accent);
    box-shadow: 0 0 0 8px var(--accent-ring);
  }
  .is-cancel .status-icon {
    background: var(--warn-soft);
    color: var(--warn);
    box-shadow: 0 0 0 8px var(--warn-ring);
  }
  .badge {
    display: inline-block;
    margin-bottom: 10px;
    padding: 3px 10px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
  }
  .is-ok .badge { background: var(--accent-soft); color: var(--accent); }
  .is-cancel .badge { background: var(--warn-soft); color: var(--warn); }
  h1 {
    margin: 0 0 12px;
    font-size: 20px;
    line-height: 1.4;
    font-weight: 700;
    letter-spacing: -0.02em;
  }
  .desc {
    margin: 0 0 24px;
    font-size: 13.5px;
    line-height: 1.75;
    color: var(--muted);
    text-wrap: balance;
  }
  .footer-pill {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 14px;
    border-radius: 10px;
    background: var(--pill-bg);
    border: 1px solid var(--pill-border);
    font-size: 12px;
    color: var(--muted);
    text-align: left;
  }
  .shortcut {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    white-space: nowrap;
    flex-shrink: 0;
  }
  kbd {
    display: inline-block;
    padding: 2px 7px;
    border-radius: 5px;
    background: var(--kbd-bg);
    border: 1px solid var(--kbd-border);
    box-shadow: 0 1px 0 var(--kbd-border);
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 11px;
    font-weight: 600;
    color: var(--ink);
  }
  @media (max-width: 440px) {
    .card { padding: 26px 22px 22px; }
    .footer-pill { flex-direction: column; align-items: flex-start; }
  }
</style>
</head>
<body>
  <main class="card ${stateClass}">
    <div class="brand">${BRAND_MARK_SVG}<span><strong>AIR</strong>eda</span></div>
    <div class="status-icon">${ok ? CHECK_ICON_SVG : CANCEL_ICON_SVG}</div>
    <div class="badge">${badge}</div>
    <h1>${heading}</h1>
    <p class="desc">${description}</p>
    <div class="footer-pill">
      <span>${hint}</span>
      <span class="shortcut"><kbd>${closeShortcut}</kbd> で閉じる</span>
    </div>
  </main>
</body>
</html>`;
}

const CALLBACK_HEADERS = {
  'Content-Type': 'text/html; charset=utf-8',
  'Cache-Control': 'no-store',
  'Referrer-Policy': 'no-referrer',
  'X-Content-Type-Options': 'nosniff',
  'Content-Security-Policy': "default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'",
};

function resolveDisplayName(identity, fallback = '') {
  const display = typeof identity?.display_name === 'string' ? identity.display_name.trim() : '';
  if (display) return display;
  const userId = typeof identity?.user_id === 'string' ? identity.user_id.trim() : '';
  return userId || fallback;
}

async function fetchIdentity(origin, token, timeoutMs = 20000) {
  const headers = { authorization: 'Bearer ' + token };
  return (await checked(await fetch(origin + '/api/v1/mcp/identity', {
    headers,
    redirect: 'error',
    signal: AbortSignal.timeout(timeoutMs),
  }))).json();
}

// The system browser owns the login session. The one-time code is bound to
// this loopback listener and its verifier. Credentials stay in the main process.
async function signIn(origin, openBrowser) {
  const nonce = randomBytes(32).toString('base64url');
  const verifier = randomBytes(48).toString('base64url');
  let done;
  const code = new Promise(resolve => { done = resolve; });
  const server = http.createServer((request, response) => {
    let url;
    try { url = new URL(request.url, 'http://127.0.0.1'); }
    catch { response.writeHead(400, CALLBACK_HEADERS).end(renderCallbackPage('invalid')); return; }
    if (request.method !== 'GET' || url.pathname !== '/callback' || url.searchParams.get('state') !== nonce) {
      response.writeHead(400, CALLBACK_HEADERS).end(renderCallbackPage('invalid'));
      return;
    }
    const value = url.searchParams.get('code');
    response.writeHead(200, CALLBACK_HEADERS).end(renderCallbackPage(value ? 'success' : 'cancel'));
    done(value);
  });
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const timer = setTimeout(() => done(null), 5 * 60 * 1000);
  const redirect = `http://127.0.0.1:${server.address().port}/callback`;
  const post = async (path, body, headers) => (await checked(await fetch(origin + path,
    { method: 'POST', body, headers, redirect: 'error', signal: AbortSignal.timeout(20000) }))).json();
  try {
    const { client_id } = await post('/oauth/register', JSON.stringify({
      client_name: 'AIR-eda Desktop', redirect_uris: [redirect], token_endpoint_auth_method: 'none',
    }), { 'content-type': 'application/json' });
    const resource = origin + '/mcp';
    const params = new URLSearchParams({ client_id, resource, response_type: 'code', redirect_uri: redirect,
      state: nonce, scope: 'mcp:read mcp:write mcp:library:write', code_challenge_method: 'S256',
      code_challenge: createHash('sha256').update(verifier).digest('base64url') });
    await openBrowser(origin + '/oauth/authorize?' + params);
    const value = await code;
    if (!value) throw new Error('ログインをキャンセルしたか、有効時間を過ぎました。');
    const tokens = await post('/oauth/token', new URLSearchParams({ client_id, resource, grant_type: 'authorization_code',
      redirect_uri: redirect, code: value, code_verifier: verifier }));
    const identity = await fetchIdentity(origin, tokens.access_token);
    if (!identity.user_id) throw new Error('アカウントを確認できませんでした。');
    return {
      token: tokens.access_token,
      account: identity.user_id,
      displayName: resolveDisplayName(identity, identity.user_id),
      client: client_id,
    };
  } finally {
    clearTimeout(timer);
    server.close();
    server.closeAllConnections();
  }
}
module.exports = { signIn, checked, renderCallbackPage, fetchIdentity, resolveDisplayName };
