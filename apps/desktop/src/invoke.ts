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
  if (device === undefined || device === LOCAL) return invoke<T>(command, value);
  const r = await invoke<T>(command, { ...value, device });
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
