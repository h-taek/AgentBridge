// core 실행 파일 다루기(spec/03 2.1·2.2·12.1절): 경로 계산, 버전 읽기·비교, self-install, serve 띄우기.
// vscode에 의존하지 않는다(시험이 가짜 core로 연결 흐름을 돌린다).
import { execFile, spawn } from 'child_process';
import { existsSync } from 'fs';
import { join } from 'path';
import { coreExecutable } from './platform';

export type SelfInstallOutcome = 'installed' | 'unchanged' | 'core-running' | 'newer-installed' | 'old-windows';

export interface CoreLocation {
  /** core를 띄울 때 줄 HOME. 개발 창은 격리 HOME일 수 있다. */
  home: string;
  dev: boolean;
  /** 저장 루트 — 설치본 `~/ergane`, 개발 `~/ergane/dev`. */
  root: string;
  sock: string;
  /** 설치본 실행 파일 `~/ergane/bin/ergane`. */
  installedExe: string;
  /** 익스텐션 패키지가 싣고 온 실행 파일. */
  bundledExe: string;
}

export function coreLocation(opts: { home: string; dev: boolean; extensionPath: string }): CoreLocation {
  const installedRoot = join(opts.home, 'ergane');
  const root = opts.dev ? join(installedRoot, 'dev') : installedRoot;
  return {
    home: opts.home,
    dev: opts.dev,
    root,
    sock: join(root, 'core.sock'),
    installedExe: join(installedRoot, 'bin', coreExecutable),
    bundledExe: join(opts.extensionPath, 'apps', 'extension', 'bin', coreExecutable),
  };
}

// ─── 버전 비교 — crates/shared/src/version.rs의 compare_versions와 같은 규칙 ───
// 글자가 같을 때만 0. semver로 먼저 가리고, 같은 semver 안에서는 미리 빌드 `-dev.<번호>`(번호 오름차순) < 배포 < `+dev.local`
// < `+dev.<빌드 시각>`(시각 오름차순).
// 같은 semver·같은 시각에 난수만 다르면 a를 새것으로 본다. 한쪽이 읽히지 않으면 읽히는 쪽이 새것이다.

interface ParsedVersion {
  semver: [number, number, number];
  /** 0 미리 빌드, 1 배포, 2 `+dev.local`, 3 `+dev.<시각>`. */
  devRank: 0 | 1 | 2 | 3;
  stamp: bigint;
}

function parseVersion(raw: string): ParsedVersion | null {
  const trimmed = raw.trim();
  const plus = trimmed.indexOf('+');
  const corePart = plus >= 0 ? trimmed.slice(0, plus) : trimmed;
  const meta = plus >= 0 ? trimmed.slice(plus + 1) : null;
  const dash = corePart.indexOf('-');
  const pre = dash >= 0 ? corePart.slice(dash + 1) : null;
  const nums = (dash >= 0 ? corePart.slice(0, dash) : corePart).split('.');
  if (nums.length !== 3 || !nums.every((n) => /^\d+$/.test(n))) return null;
  const semver = nums.map(Number) as [number, number, number];
  if (meta === null) {
    if (pre === null) return { semver, devRank: 1, stamp: 0n };
    // `-dev.<번호>`가 아닌 pre-release는 번호 0으로 본다.
    const n = /^dev\.(\d+)$/.exec(pre)?.[1];
    return { semver, devRank: 0, stamp: BigInt(n ?? 0) };
  }
  const first = meta.startsWith('dev.') ? meta.slice(4).split('.')[0] : '';
  if (/^\d+$/.test(first)) return { semver, devRank: 3, stamp: BigInt(first) };
  return { semver, devRank: 2, stamp: 0n };
}

export function compareVersions(a: string, b: string): -1 | 0 | 1 {
  const x = a.trim();
  const y = b.trim();
  if (x === y) return 0;
  const pa = parseVersion(x);
  const pb = parseVersion(y);
  if (!pa || !pb) return pa ? 1 : pb ? -1 : 1;
  for (let i = 0; i < 3; i++) {
    if (pa.semver[i] !== pb.semver[i]) return pa.semver[i] > pb.semver[i] ? 1 : -1;
  }
  if (pa.devRank !== pb.devRank) return pa.devRank > pb.devRank ? 1 : -1;
  if (pa.stamp !== pb.stamp) return pa.stamp > pb.stamp ? 1 : -1;
  return 1;
}

// ─── 실행 파일 부르기 ───

function run(exe: string, args: string[], env: NodeJS.ProcessEnv, timeoutMs: number): Promise<{ code: number; stdout: string; stderr: string }> {
  return new Promise((resolve, reject) => {
    execFile(exe, args, { env, timeout: timeoutMs, encoding: 'utf8', windowsHide: true }, (err, stdout, stderr) => {
      if (err && typeof err.code !== 'number') {
        reject(new Error(`${exe} ${args.join(' ')} 실행 실패: ${err.message}`));
        return;
      }
      resolve({ code: err ? (err.code as number) : 0, stdout, stderr });
    });
  });
}

/** 실행 파일의 `--version` 한 줄. hello에 싣는 화면 버전이다. */
export async function readVersion(exe: string, env: NodeJS.ProcessEnv = process.env): Promise<string> {
  const r = await run(exe, ['--version'], env, 5_000);
  const v = r.stdout.trim();
  if (r.code !== 0 || !v) throw new Error(`${exe} --version이 버전을 내지 않았다: ${r.stderr.trim()}`);
  return v;
}

/** 싣고 온 실행 파일의 `self-install`(spec/03 12.1절). 결과 낱말을 돌려준다. */
export async function selfInstall(exe: string, env: NodeJS.ProcessEnv = process.env): Promise<SelfInstallOutcome> {
  const r = await run(exe, ['self-install'], env, 60_000);
  const word = r.stdout.trim().split('\n').pop()?.trim();
  if (word === 'installed' || word === 'unchanged' || word === 'core-running' || word === 'newer-installed' || word === 'old-windows') return word;
  throw new Error(`self-install 실패(종료 코드 ${r.code}): ${r.stderr.trim() || r.stdout.trim()}`);
}

/** 이 익스텐션의 옛 이름. */
export const OLD_EXTENSION_ID = 'h-taek.agentbridge';

/**
 * 이 창에 옛 익스텐션(기능이 있는 판)이 깔려 있고 그 데이터를 아직 옮기지 않았는가. 켜지는 중이면 창 표시를 아직 쓰지 않아 core가
 * 알아보지 못하고, 그때 옮기면 옛 익스텐션이 빈 저장소를 새로 만든다. `oldMain`은 옛 익스텐션 매니페스트의 `main`이다(마지막 판에는
 * 없다).
 */
export function oldExtensionHoldsData(oldMain: unknown, home: string): boolean {
  return oldMain !== undefined && existsSync(join(home, 'agentbridge')) && !existsSync(join(home, 'ergane'));
}

export interface ServeHandle {
  /** 띄운 serve가 끝나면 풀린다. 잠금을 못 잡은 serve는 바로 끝난다. */
  exited: Promise<void>;
}

/** core 서버를 떼어 띄운다. 창이 닫혀도 core는 붙은 화면이 모두 떠난 뒤 스스로 내려간다(spec/03 2.1절). */
export function spawnServe(exe: string, dev: boolean, env: NodeJS.ProcessEnv = process.env): ServeHandle {
  const child = spawn(exe, dev ? ['serve', '--dev'] : ['serve'], { env, detached: true, stdio: 'ignore', windowsHide: true });
  const exited = new Promise<void>((resolve) => {
    child.once('exit', () => resolve());
    child.once('error', () => resolve());
  });
  child.unref();
  return { exited };
}
