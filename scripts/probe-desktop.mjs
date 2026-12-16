#!/usr/bin/env node
// 개발 데스크톱 앱의 검사 통로(계획 2.2절)를 부른다. 개발 앱(`pnpm --filter @agentbridge/desktop dev`)이 떠 있어야 한다.
//
//   node scripts/probe-desktop.mjs <JS 파일>      파일 내용을 메인 웹뷰에서 돌린다
//   node scripts/probe-desktop.mjs -e '<JS>'      인자로 준 JS를 돌린다
//   node scripts/probe-desktop.mjs --shot <경로>  창을 PNG로 찍는다
//
// JS는 `(async () => <JS>)()`의 `<JS>` 자리에 들어간다. 식이면 그 값이, 여러 문장이면 `{ ...; return 값; }`처럼
// 블록으로 쓰고 `return`한 값이 결과다. 결과는 JSON으로 표준 출력에 나온다. 실패하면 오류를 표준 오류에 내고 1로 끝난다.
import { readFileSync } from 'node:fs';
import { createConnection } from 'node:net';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { randomUUID } from 'node:crypto';

const LIMIT_MS = 40_000;

function usage() {
  console.error('사용법: probe-desktop.mjs (<JS 파일> | -e <JS> | --shot <경로>)');
  process.exit(2);
}

const [flag, value, ...rest] = process.argv.slice(2);
if (!flag || rest.length > 0) usage();

const id = randomUUID();
let request;
if (flag === '-e') {
  if (value === undefined) usage();
  request = { id, eval: value };
} else if (flag === '--shot') {
  if (value === undefined) usage();
  request = { id, shot: resolve(value) };
} else if (value === undefined && !flag.startsWith('-')) {
  request = { id, eval: readFileSync(flag, 'utf8') };
} else {
  usage();
}

// 개발 앱과 같은 위치: 개발 core 루트(<HOME>/agentbridge/dev), HOME은 AGENTBRIDGE_DEV_HOME이 있으면 그것이다.
const sock = join(process.env.AGENTBRIDGE_DEV_HOME || homedir(), 'agentbridge/dev/desktop-probe.sock');

const conn = createConnection(sock);
const timer = setTimeout(() => fail(`${LIMIT_MS / 1000}초 안에 답이 오지 않았다`), LIMIT_MS);
let buffered = '';

function fail(message, code = 1) {
  console.error(`probe-desktop: ${message}`);
  process.exit(code);
}

conn.on('connect', () => conn.write(`${JSON.stringify(request)}\n`));
conn.on('error', (e) => {
  if (e.code === 'ENOENT' || e.code === 'ECONNREFUSED') fail(`개발 앱의 검사 통로가 열려 있지 않다(${sock})`, 2);
  fail(e.message);
});
conn.on('close', () => fail('답을 받기 전에 연결이 닫혔다'));
conn.on('data', (chunk) => {
  buffered += chunk;
  const end = buffered.indexOf('\n');
  if (end < 0) return;
  clearTimeout(timer);
  const reply = JSON.parse(buffered.slice(0, end));
  if (!reply.ok) fail(reply.error ?? '알 수 없는 오류');
  console.log(request.shot ? reply.path : JSON.stringify(reply.result));
  process.exit(0);
});
