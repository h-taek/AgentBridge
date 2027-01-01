#!/usr/bin/env node
// claude · codex · agy가 실제로 보내는 사용량 요청을 이 기기 안의 중계로 받아, 앱의 요청(crates/core/src/usage/http.rs)과 견준다.
// 발행 전에, 그리고 core 로그에 `unrecognized_response`가 보이면 돌린다.
//
//   node scripts/compare-usage-requests.mjs [claude] [codex] [agy]
//
// - 이 기기에 로그인된 CLI를 그 계정으로 띄운다. 토큰 · 계정 id는 `<가림>`으로만 찍고 어디에도 저장하지 않는다.
// - claude는 주소를 바꿀 수 없어 HTTPS 프록시로 받는다. 한 번 쓰고 지우는 인증서를 이 실행의 claude에만 믿게 한다.
// - 사용량 조회와 GET만 지나가고 나머지(모델 호출 등)는 막는다. agy는 로그인 확인이 POST라 모델 생성만 막는다.
import { execFileSync, spawn } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import https from 'node:https';
import { tmpdir } from 'node:os';
import path from 'node:path';
import tls from 'node:tls';
import { fileURLToPath } from 'node:url';

const LIMIT_MS = 45_000;
const SECRET = /authorization|cookie|api-key|session|organization|account-id|device|installation/i;
const TRANSPORT = new Set(['host', 'connection', 'content-length', 'accept-encoding', 'proxy-connection']);
const USAGE = path.join(path.dirname(fileURLToPath(import.meta.url)), '../crates/core/src/usage');
const SOURCE = path.join(USAGE, 'http.rs');
/** 맥에서 돌리는 스크립트라 맥의 글자(`imp::<이름>`)만 본다. */
const AGENTS = new Map([...readFileSync(path.join(USAGE, 'mac.rs'), 'utf8').matchAll(/const (\w+): &str = "([^"]*)"/g)].map((m) => [m[1], m[2]]));

/** http.rs의 `request`에서 그 하니스의 헤더(소문자 이름 → 값)와 경로를 읽는다. 값이 식이면 null. */
function appRequest(arm) {
  const source = readFileSync(SOURCE, 'utf8').replace(/^\s*\/\/.*$/gm, '');
  const body = source.slice(source.indexOf('fn request('), source.indexOf('enum Attempt'));
  const start = body.indexOf(`Harness::${arm} =>`);
  if (start < 0) throw new Error(`http.rs에서 ${arm} 요청을 찾지 못했다`);
  const next = body.slice(start + 1).search(/Harness::\w+ =>/);
  const text = body.slice(start, next < 0 ? undefined : start + 1 + next);
  const headers = new Map([['authorization', null]]);
  for (const m of text.matchAll(/\.header\(\s*(?:"([^"]+)"|(USER_AGENT))\s*,\s*(?:"([^"]*)"|imp::(\w+)|[^)]*)\s*,?\s*\)/g))
    headers.set((m[1] ?? 'user-agent').toLowerCase(), m[3] ?? AGENTS.get(m[4]) ?? null);
  const url = text.match(/\/(?:api\/|backend-api\/|v1internal:)[^"]*/)?.[0];
  if (!url || headers.size < 2) throw new Error(`http.rs의 ${arm} 요청을 읽지 못했다. 이 스크립트의 appRequest를 고친다`);
  return { url, headers, body: text.match(/\.body\("([^"]*)"\)/)?.[1] ?? '' };
}

const readBody = async (stream) => {
  const parts = [];
  for await (const p of stream) parts.push(p);
  return Buffer.concat(parts);
};

/** 받은 요청을 `upstream`으로 넘긴다. 사용량 요청이면 `seen`에 담는다. */
const relay = (upstream, isUsage, allowed, seen) => async (req, res) => {
  const body = await readBody(req);
  const usage = isUsage(req.url);
  if (!usage && !allowed(req)) return void res.writeHead(503).end('{}');
  const headers = { ...req.headers, host: new URL(upstream).host };
  delete headers['accept-encoding'];
  const out = https.request(upstream + req.url, { method: req.method, headers }, async (answer) => {
    const reply = await readBody(answer);
    if (usage) seen.push({ url: req.url, headers: req.headers, body: body.toString(), status: answer.statusCode, reply: reply.toString() });
    res.writeHead(answer.statusCode, { 'content-type': answer.headers['content-type'] ?? 'application/json' }).end(reply);
  });
  out.on('error', () => res.writeHead(502).end());
  out.end(body);
};

const listen = (server) => new Promise((ok) => server.listen(0, '127.0.0.1', () => ok(server.address().port)));

/** 사용량 요청이 올 때까지 CLI를 돌린다. `talk`는 띄운 프로세스에 할 말이 있을 때 쓴다. */
function run(cmd, args, options, seen, talk) {
  return new Promise((ok) => {
    const child = spawn(cmd, args, { stdio: [talk ? 'pipe' : 'ignore', 'ignore', 'ignore'], ...options });
    const done = () => {
      clearTimeout(limit);
      clearInterval(poll);
      child.kill();
      ok();
    };
    const limit = setTimeout(done, LIMIT_MS);
    const poll = setInterval(() => seen.length > 0 && done(), 200);
    child.on('error', done);
    child.on('exit', done);
    talk?.(child.stdin);
  });
}

async function agy() {
  const seen = [];
  const server = http.createServer(relay('https://daily-cloudcode-pa.googleapis.com', (u) => u.includes('retrieveUserQuotaSummary'), (r) => !/generate/i.test(r.url), seen));
  const port = await listen(server);
  await run('agy', ['--print', '/usage'], { env: { ...process.env, CLOUD_CODE_URL: `http://127.0.0.1:${port}` } }, seen);
  server.close();
  return seen[0];
}

async function codex() {
  const seen = [];
  const server = http.createServer(relay('https://chatgpt.com', (u) => u.endsWith('/wham/usage'), (r) => r.method === 'GET', seen));
  const port = await listen(server);
  const args = ['-c', `chatgpt_base_url="http://127.0.0.1:${port}/backend-api"`, 'app-server'];
  await run('codex', args, {}, seen, (stdin) => {
    stdin.on('error', () => undefined);
    const say = (o) => stdin.write(`${JSON.stringify(o)}\n`);
    say({ id: 1, method: 'initialize', params: { clientInfo: { name: 'codex-tui', version: '0' } } });
    setTimeout(() => {
      say({ method: 'initialized' });
      say({ id: 2, method: 'account/rateLimits/read' });
    }, 1500);
  });
  server.close();
  return seen[0];
}

async function claude() {
  const seen = [];
  const dir = mkdtempSync(path.join(tmpdir(), 'ergane-usage-'));
  const at = (name) => path.join(dir, name);
  const openssl = (...args) => execFileSync('openssl', args, { stdio: 'ignore' });
  try {
    openssl('req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-keyout', at('ca.key'), '-out', at('ca.pem'), '-days', '1', '-subj', '/CN=ergane-usage-compare', '-addext', 'basicConstraints=critical,CA:TRUE');
    openssl('req', '-newkey', 'rsa:2048', '-nodes', '-keyout', at('s.key'), '-out', at('s.csr'), '-subj', '/CN=api.anthropic.com');
    writeFileSync(at('ext'), 'subjectAltName=DNS:api.anthropic.com\nextendedKeyUsage=serverAuth\n');
    openssl('x509', '-req', '-in', at('s.csr'), '-CA', at('ca.pem'), '-CAkey', at('ca.key'), '-CAcreateserial', '-days', '1', '-extfile', at('ext'), '-out', at('s.pem'));
    const inner = http.createServer(relay('https://api.anthropic.com', (u) => u.startsWith('/api/oauth/usage'), (r) => r.method === 'GET', seen));
    const context = tls.createSecureContext({ key: readFileSync(at('s.key')), cert: readFileSync(at('s.pem')) });
    const proxy = http.createServer((_req, res) => res.writeHead(502).end());
    proxy.on('connect', (req, socket) => {
      socket.on('error', () => undefined);
      if (req.url !== 'api.anthropic.com:443') return void socket.end('HTTP/1.1 502 blocked\r\n\r\n');
      socket.write('HTTP/1.1 200 ok\r\n\r\n');
      const secure = new tls.TLSSocket(socket, { isServer: true, secureContext: context });
      secure.on('error', () => undefined);
      inner.emit('connection', secure);
    });
    const url = `http://127.0.0.1:${await listen(proxy)}`;
    const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLAUDE|ANTHROPIC|ERGANE)/.test(k)));
    Object.assign(env, { HTTPS_PROXY: url, https_proxy: url, NO_PROXY: '', no_proxy: '', NODE_EXTRA_CA_CERTS: at('ca.pem') });
    await run('claude', ['-p', '/usage'], { env, cwd: dir }, seen);
    proxy.close();
    return seen[0];
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const TARGETS = { claude: ['Claude', claude], codex: ['Codex', codex], agy: ['Agy', agy] };
const picked = process.argv.slice(2);
const names = picked.length ? picked : Object.keys(TARGETS);
if (names.some((n) => !TARGETS[n])) {
  console.error(`모르는 CLI: ${names.filter((n) => !TARGETS[n]).join(' ')} (claude · codex · agy)`);
  process.exit(2);
}
const results = await Promise.all(names.map(async (n) => [n, appRequest(TARGETS[n][0]), await TARGETS[n][1]()]));
let missing = false;
for (const [name, app, real] of results) {
  console.log(`\n${name}`);
  if (!real) {
    missing = true;
    console.log('  CLI의 사용량 요청을 받지 못했다(설치 · 로그인 · 요청 방식이 바뀌었는지 본다)');
    continue;
  }
  const row = (label, theirs, ours) => console.log(`  ${theirs === ours ? '같음' : '다름'}  ${label}${theirs === ours ? '' : `\n          CLI: ${theirs}\n          앱:  ${ours}`}`);
  row('경로', real.url, app.url);
  for (const key of new Set([...Object.keys(real.headers), ...app.headers.keys()])) {
    if (TRANSPORT.has(key)) continue;
    const theirs = real.headers[key];
    const ours = app.headers.get(key);
    const show = (v) => (SECRET.test(key) ? '<가림>' : v);
    // 앱의 값이 식(토큰 · 계정 id)이면 있는지만 본다.
    if (theirs !== undefined && ours === null) row(key, '있음', '있음');
    else row(key, theirs === undefined ? '(없음)' : show(theirs), ours === undefined ? '(없음)' : ours === null ? '있음' : show(ours));
  }
  row('본문', real.body || '(없음)', app.body || '(없음)');
  console.log(`  CLI가 받은 답: ${real.status}`);
}
process.exit(missing ? 1 : 0);
