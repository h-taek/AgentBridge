// 백엔드 명령 호출. 백엔드 오류는 `{ kind, message, data? }` 하나다(계획 3.1절).
import { invoke } from '@tauri-apps/api/core';

export class AppError extends Error {
  constructor(
    readonly kind: string,
    message: string,
    readonly data?: unknown,
  ) {
    super(message);
    this.name = 'AppError';
  }
}

/** 백엔드가 보낸 오류 객체를 `AppError`로 바꾼다. 형식 밖의 오류(Tauri의 '명령 없음' 문자열 등)는 `unavailable`이다. */
export function toAppError(e: unknown): AppError {
  if (e instanceof AppError) return e;
  if (typeof e === 'object' && e !== null && 'kind' in e && 'message' in e) {
    const { kind, message, data } = e as { kind: unknown; message: unknown; data?: unknown };
    if (typeof kind === 'string' && typeof message === 'string') return new AppError(kind, message, data);
  }
  return new AppError('unavailable', e instanceof Error ? e.message : String(e));
}

export async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (e) {
    throw toAppError(e);
  }
}
