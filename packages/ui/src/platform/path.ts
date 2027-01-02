// 경로의 글자 규칙(spec/03 15.3절). 안쪽 모양은 `/`로 쓴 절대 경로 하나다: `/Users/…`, `C:/Users/…`, `//서버/공유/…`.
// 도는 기기가 아니라 글자 모양으로 판정하므로 다른 운영체제의 원격 기기 경로도 같은 함수가 다룬다. `read`와 `fromFileUrl` 말고는
// 안쪽 모양의 경로를 받는다. 백엔드의 `crates/platform/src/path/text.rs`와 같은 규칙이고 `path-cases.json`이 어긋남을 잡는다.
import type { Os } from './index.ts';

const DRIVE = /^[A-Za-z]:(?=[\\/]|$)/;
const SHARE = /^[\\/]{2}[^\\/]+[\\/][^\\/]+/;
/** Windows의 긴 경로 접두사 `\\?\` · `\\.\`. */
const LONG = /^[\\/]{2}[?.][\\/]/;
/** 안쪽 모양의 뿌리. 여기서는 더 올라가지 않는다. */
const ROOT = /^(?:[A-Z]:\/|\/\/[^/]+\/[^/]+\/?|\/)/;

export const isAbsolute = (path: string): boolean => path.startsWith('/') || DRIVE.test(path) || SHARE.test(path) || LONG.test(path);
export const isWindows = (path: string): boolean => DRIVE.test(path) || SHARE.test(path) || LONG.test(path);

/** 사용자가 적거나 운영체제가 준 글을 안쪽 모양으로. Windows의 절대 경로가 아니면 그대로다(macOS에서는 `\`가 이름의 글자다). */
export function read(text: string): string {
  const long = LONG.test(text) ? text.slice(4) : null;
  const path = long === null ? text : long.replace(/^UNC(?=[\\/])/i, '\\');
  let root: string;
  let rest: string;
  if (DRIVE.test(path)) {
    root = `${path[0].toUpperCase()}:/`;
    rest = path.slice(2);
  } else if (SHARE.test(path)) {
    const [, , server, share, ...names] = path.split(/[\\/]/);
    root = `//${server}/${share}/`;
    rest = names.join('/');
  } else {
    return text;
  }
  const names: string[] = [];
  for (const name of rest.split(/[\\/]/)) {
    if (name === '..') names.pop();
    else if (name !== '' && name !== '.') names.push(name);
  }
  return root + names.join('/');
}

/** 상위 폴더. 뿌리(`/` · `C:/` · `//서버/공유/`)이거나 절대 경로가 아니면 null이다. */
export function parent(path: string): string | null {
  const root = ROOT.exec(path)?.[0];
  if (root === undefined) return null;
  const rest = path.slice(root.length).replace(/\/+$/, '');
  if (rest === '') return null;
  const cut = rest.lastIndexOf('/');
  return cut < 0 ? root : root + rest.slice(0, cut);
}

/** 마지막 이름. 뿌리는 빈 글이다. */
export function name(path: string): string {
  const rest = path.slice(ROOT.exec(path)?.[0].length ?? 0).replace(/\/+$/, '');
  return rest.slice(rest.lastIndexOf('/') + 1);
}

/** 폴더 아래의 경로를 잇는다. */
export const join = (folder: string, ...names: string[]): string => [folder.replace(/\/+$/, ''), ...names].join('/');

/** 사용자가 적은 절대 경로의 `.` · `..`를 푼다. POSIX 경로의 `\`는 이름의 일부다. */
export function normalize(path: string, rejectAboveRoot = false): string | null {
  if (isWindows(path)) return read(path);
  const parts: string[] = [];
  for (const part of path.split('/')) {
    if (part === '..') {
      if (parts.length === 0 && rejectAboveRoot) return null;
      parts.pop();
    } else if (part !== '' && part !== '.') parts.push(part);
  }
  return `/${parts.join('/')}`;
}

/** 경로를 견줄 때만 글자 모양을 맞춘다. 디스크에 있는 이름은 그대로 쓴다. */
export const comparisonKey = (path: string): string => {
  const text = path.replace(/\/+$/, '').normalize('NFC');
  return isWindows(path) ? text.toLowerCase() : text;
};

export const equal = (a: string, b: string): boolean => comparisonKey(a) === comparisonKey(b);

/** `folder` 아래의 마디들. 아래가 아니면 null이다. */
function below(folder: string, path: string): string[] | null {
  if (isWindows(folder) !== isWindows(path)) return null;
  const base = comparisonKey(folder);
  const target = comparisonKey(path);
  if (!target.startsWith(`${base}/`) || target === base) return null;
  const parts = path.replace(/\/+$/, '').split('/');
  return parts.slice(base.split('/').length);
}

/** `folder` 안에 있는가. 폴더 자신은 아니다. */
export const isUnder = (folder: string, path: string): boolean => below(folder, path) !== null;

/** `folder`에서 잰 상대 경로. 그 안에 없으면 받은 경로 그대로다. */
export const relative = (folder: string, path: string): string => below(folder, path)?.join('/') ?? path;

/** 화면에 보이거나 복사할 모양. `os`는 그 경로가 있는 기기의 운영체제다. */
export const show = (path: string, os: Os): string => (os === 'windows' ? path.replaceAll('/', '\\') : path);

/** `file://` 주소의 경로. 그런 주소가 아니면 null이다. */
export function fromFileUrl(url: string): string | null {
  try {
    const { protocol, host, pathname } = new URL(url);
    if (protocol !== 'file:') return null;
    const path = decodeURIComponent(pathname);
    return read(host ? `//${host}${path}` : path.replace(/^\/(?=[A-Za-z]:(?:\/|$))/, ''));
  } catch {
    return null;
  }
}
