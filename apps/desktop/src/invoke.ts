// 백엔드 명령 호출. 백엔드 오류는 `{ kind, message, text?, data? }` 하나다(계획 3.1절). 화면은 `text`로
// 표시 언어의 문장을 만들어 `AppError.message`로 쓰고(spec/03 5.1절), 백엔드의 원문은 `raw`에 둔다.
// 원격 호스트의 파일 · git · GitHub · 커널 · 모바일은 같은 명령에 `device`를 달아 보낸다(spec/03 14.1절). 기기는 인자의 경로에서 읽고, 답의 경로에
// 다시 붙인다(core/ref.ts).
import { invoke } from '@tauri-apps/api/core';
import type { Text } from '@ergane/ui/messages';
import { errorSentence } from './i18n';
import { idOf, LOCAL, splitRef, unwrapOut, wrapIn, type Device } from './core/ref';

export class AppError extends Error {
  /** 백엔드의 원문(국문). 에이전트에게 돌려주는 글과 로그에 쓴다. */
  raw: string;
  constructor(
    readonly kind: string,
    message: string,
    readonly data?: unknown,
  ) {
    super(message);
    this.raw = message;
    this.name = 'AppError';
  }
}

/** 백엔드가 보낸 오류 객체를 `AppError`로 바꾼다. 형식 밖의 오류(Tauri의 '명령 없음' 문자열 등)는 `unavailable`이다. */
export function toAppError(e: unknown): AppError {
  if (e instanceof AppError) return e;
  if (typeof e === 'object' && e !== null && 'kind' in e && 'message' in e) {
    const { kind, message, text, data } = e as { kind: unknown; message: unknown; text?: Text; data?: unknown };
    if (typeof kind === 'string' && typeof message === 'string') {
      const out = new AppError(kind, errorSentence(kind, message, text), data);
      out.raw = message;
      return out;
    }
  }
  return new AppError('unavailable', e instanceof Error ? e.message : String(e));
}

/** 에이전트에게 돌려주거나 로그에 남길 원문. */
export const rawMessage = (e: unknown): string => (e instanceof AppError ? e.raw : e instanceof Error ? e.message : String(e));

/**
 * 파일 내용을 싣는 답을 푼다(만드는 쪽은 `src-tauri/src/service/mod.rs`의 `answer`): `[머리 길이 u32 LE][머리 JSON][글 바이트…]`.
 * 파일의 BOM은 내용의 일부라 떼지 않는다.
 */
export function unpackTexts(answer: unknown): unknown {
  // 앱 프로토콜이 막혀 Tauri가 다른 길로 보내면 바이트가 숫자 배열로 온다.
  const buffer = Array.isArray(answer) ? new Uint8Array(answer).buffer : answer;
  if (!(buffer instanceof ArrayBuffer)) return answer;
  const read = (from: number, size: number) => new TextDecoder('utf-8', { ignoreBOM: true }).decode(new Uint8Array(buffer, from, size));
  const size = new DataView(buffer).getUint32(0, true);
  const { value, texts } = JSON.parse(read(4, size)) as { value: Record<string, unknown>; texts: [string, number][] };
  let at = 4 + size;
  for (const [key, bytes] of texts) {
    value[key] = read(at, bytes);
    at += bytes;
  }
  return value;
}

/** 답에 파일 내용이 실리는 명령. */
const TEXT_RESULT: ReadonlySet<string> = new Set(['fs_read', 'fs_read_more', 'git_diff_open', 'github_pr_diff_open', 'fs_compare']);

const ROUTED = /^(fs|git|github|kernel|mobile)_/;
/** 답이 글자(또는 글자 목록)인 명령의 뜻. */
const PATH_RESULT: ReadonlySet<string> = new Set(['fs_copy', 'fs_real_path', 'git_toplevel']);

async function routed<T>(command: string, args: Record<string, unknown>, at: Device | undefined): Promise<T> {
  let { device = at, value } = unwrapOut(args);
  // 커널은 id로 부른다. 어느 기기의 커널인지 id에 있다.
  if (command.startsWith('kernel_') && typeof args.id === 'string') {
    const k = splitRef(args.id);
    device = k.device;
    value = { ...value, id: k.path };
  }
  const run = async (args: Record<string, unknown>) => {
    const answer = await invoke<T>(command, args);
    return TEXT_RESULT.has(command) ? (unpackTexts(answer) as T) : answer;
  };
  if (device === undefined || device === LOCAL) return run(value);
  const r = await run({ ...value, device });
  if (command === 'kernel_start') return idOf(device, r as string) as T;
  return wrapIn(device, r, PATH_RESULT.has(command) ? 'path' : '');
}

/** `device`: 인자에 경로가 없는 명령(모바일 · 구독)을 보낼 기기. */
export async function call<T>(command: string, args?: Record<string, unknown>, device?: Device): Promise<T> {
  try {
    return ROUTED.test(command) ? await routed<T>(command, args ?? {}, device) : await invoke<T>(command, args);
  } catch (e) {
    throw toAppError(e);
  }
}

/**
 * 글 하나(`content` 인자)를 싣는 명령을 부른다. 글은 JSON 글자가 아니라 몸에 바이트로, 나머지 인자는 머리에 ASCII로만 적은 JSON으로 보낸다
 * (받는 쪽은 `src-tauri/src/service/mod.rs`의 `read_params`).
 */
export async function sendText<T>(command: string, args: Record<string, unknown>, content: string, device: Device): Promise<T> {
  const head = JSON.stringify(device === LOCAL ? args : { ...args, device }).replace(
    /[^\x20-\x7e]/g,
    (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`,
  );
  try {
    return await invoke<T>(command, new TextEncoder().encode(content), { headers: { 'ergane-args': head } });
  } catch (e) {
    throw toAppError(e);
  }
}
