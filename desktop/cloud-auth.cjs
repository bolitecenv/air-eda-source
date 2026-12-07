const http = require('node:http');
const { createHash, randomBytes } = require('node:crypto');

async function checked(response) {
  if (!response.ok) {
    const body = await response.json().catch(() => ({}));
    throw Object.assign(new Error(body.error_description || body.error || `HTTP ${response.status}`), {status: response.status});
  }
  return response;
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
    catch { response.writeHead(400).end(); return; }
    if (request.method !== 'GET' || url.pathname !== '/callback' || url.searchParams.get('state') !== nonce) {
      response.writeHead(400).end();
      return;
    }
    const value = url.searchParams.get('code');
    response.writeHead(200, { 'Content-Type': 'text/plain; charset=utf-8', 'Cache-Control': 'no-store' })
      .end(value ? 'AIR-eda に戻ってください。' : 'ログインをキャンセルしました。');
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
    const headers = { authorization: 'Bearer ' + tokens.access_token };
    const identity = await (await checked(await fetch(origin + '/api/v1/mcp/identity',
      { headers, redirect: 'error', signal: AbortSignal.timeout(20000) }))).json();
    if (!identity.user_id) throw new Error('アカウントを確認できませんでした。');
    return { token: tokens.access_token, account: identity.user_id, displayName: identity.display_name || identity.user_id, client: client_id };
  } finally {
    clearTimeout(timer);
    server.close();
    server.closeAllConnections();
  }
}
module.exports = { signIn, checked };
