// CLI가 로컬에 둔 자격증명을 읽는다. 읽기만 한다 — 쓰지 않고, 지우지 않고, 갱신하지 않는다.
//
// OS를 건드리는 부분(Keychain, 파일, 환경변수, 홈 경로)은 CredentialIO로 빼서 주입한다.
// 그래야 판정 로직이 테스트에서 실제 키체인 없이 돈다.
//
// 반환값에는 액세스 토큰과 비비밀 부가 정보(계정 id·요금제·만료 시각)만 싣는다. 리프레시 토큰은 읽지도 않는다.

import { execFileSync } from 'child_process';
import { readFileSync } from 'fs';
import { homedir } from 'os';
import { join } from 'path';

export interface CredentialIO {
  readKeychain(service: string, account?: string): string | null;
  readTextFile(path: string): string | null;
  env: Record<string, string | undefined>;
  home: string;
}

export interface ClaudeCredential {
  accessToken: string;
  subscriptionType: string | null;
  rateLimitTier: string | null;
}

export interface CodexCredential {
  accessToken: string;
  accountId: string | null;
}

export interface AgyCredential {
  accessToken: string;
  /** epoch ms. 벤더가 안 주면 null. */
  expiresAt: number | null;
}

type Obj = Record<string, unknown>;

const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null;

const parse = (text: string | null): Obj | null => {
  if (text === null) return null;
  try {
    const v: unknown = JSON.parse(text);
    return isObj(v) ? v : null;
  } catch {
    return null;
  }
};

/** 빈 문자열은 토큰이 아니다 — 자격증명이 없는 것과 같이 다룬다. */
const token = (v: unknown): string | null => (typeof v === 'string' && v.length > 0 ? v : null);

const isoMs = (v: unknown): number | null => {
  if (typeof v !== 'string') return null;
  const t = Date.parse(v);
  return Number.isFinite(t) ? t : null;
};

export function formatClaudePlan(
  subscriptionType: string | null,
  rateLimitTier: string | null,
): string | null {
  if (!subscriptionType) return null;
  const base = subscriptionType[0].toUpperCase() + subscriptionType.slice(1);
  const mult = rateLimitTier ? /_(\d+x)$/.exec(rateLimitTier) : null;
  return mult ? `${base} ${mult[1]}` : base;
}

// claude — Keychain을 먼저 보고, 없거나 깨졌으면 파일을 본다.
export function readClaudeCredential(io: CredentialIO): ClaudeCredential | null {
  const dir = io.env.CLAUDE_CONFIG_DIR ?? join(io.home, '.claude');
  const sources = [
    () => io.readKeychain('Claude Code-credentials'),
    () => io.readTextFile(join(dir, '.credentials.json')),
  ];
  for (const read of sources) {
    const oauth = parse(read())?.claudeAiOauth;
    if (!isObj(oauth)) continue;
    const accessToken = token(oauth.accessToken);
    if (accessToken) {
      return {
        accessToken,
        subscriptionType: token(oauth.subscriptionType),
        rateLimitTier: token(oauth.rateLimitTier),
      };
    }
  }
  return null;
}

// codex — Keychain을 쓰지 않는다. 평문 auth.json 하나뿐이다.
export function readCodexCredential(io: CredentialIO): CodexCredential | null {
  const dir = io.env.CODEX_HOME ?? join(io.home, '.codex');
  const tokens = parse(io.readTextFile(join(dir, 'auth.json')))?.tokens;
  if (!isObj(tokens)) return null;
  const accessToken = token(tokens.access_token);
  if (!accessToken) return null;
  return { accessToken, accountId: token(tokens.account_id) };
}

// agy — Keychain과 토큰 파일 두 곳에 둔다. agy 1.5.x는 Keychain에 쓰다 실패하면 파일에 쓰고,
// 그때 Keychain 항목은 사라지거나 옛 토큰으로 남는다. 그래서 둘 다 읽고 만료가 늦은 쪽을 쓴다.
// Keychain 값은 go-keyring이 쓴 것이라 base64 접두사가 붙는다.
export function readAgyCredential(io: CredentialIO): AgyCredential | null {
  const sources = [
    io.readKeychain('gemini', 'antigravity'),
    io.readTextFile(join(io.home, '.gemini', 'antigravity-cli', 'antigravity-oauth-token')),
  ];
  let best: AgyCredential | null = null;
  for (const raw of sources) {
    const c = raw === null ? null : parseAgy(raw);
    if (c && (!best || (c.expiresAt ?? 0) > (best.expiresAt ?? 0))) best = c;
  }
  return best;
}

function parseAgy(raw: string): AgyCredential | null {
  const PREFIX = 'go-keyring-base64:';
  const text = raw.startsWith(PREFIX)
    ? Buffer.from(raw.slice(PREFIX.length), 'base64').toString('utf8')
    : raw;
  const block = parse(text)?.token;
  if (!isObj(block)) return null;
  const accessToken = token(block.access_token);
  if (!accessToken) return null;
  return { accessToken, expiresAt: isoMs(block.expiry) };
}

// 실제 OS를 읽는 구현. macOS 기준이다 — Windows는 spec/01_windows_port를 따른다.
export function systemCredentialIO(): CredentialIO {
  return {
    readKeychain(service, account) {
      const args = ['find-generic-password', '-s', service, '-w'];
      if (account) args.push('-a', account);
      try {
        return execFileSync('security', args, { encoding: 'utf8' }).trim();
      } catch {
        return null;
      }
    },
    readTextFile(path) {
      try {
        return readFileSync(path, 'utf8');
      } catch {
        return null;
      }
    },
    env: process.env,
    home: homedir(),
  };
}
