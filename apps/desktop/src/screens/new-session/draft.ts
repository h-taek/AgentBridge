// 새 세션 화면이 쓰는 값. 화면이 사라졌다 다시 떠도(보드와 오가기) 쓰던 글·파일·고른 값이 남도록 모듈에 둔다.
// 제출이 끝나야 글과 파일이 비워진다.
import { createSignal } from 'solid-js';
import { convertFileSrc } from '@tauri-apps/api/core';
import type { Harness } from '@agentbridge/ui/protocol';
import { fsSize } from '../../panels/files/api';
import { basename } from '../../state/actions';
import { mediaKind } from '../../tabs/editor/media';

export interface AttachedFile {
  id: number;
  /** 원래 경로. */
  path: string;
  name: string;
  /** 바이트. 읽지 못했으면 null. */
  size: number | null;
  /** 이미지면 이름표에 보일 작은 미리보기 주소. */
  preview?: string;
}

export const [prompt, setPrompt] = createSignal('');
export const [files, setFiles] = createSignal<AttachedFile[]>([]);
export const [harness, setHarness] = createSignal<Harness>('claude');
/** 고른 모델·effort. null이면 고른 적 없음(목록의 첫 모델과 그 모델의 처음 쓸 effort). */
export const [modelPick, setModelPick] = createSignal<string | null>(null);
export const [effortPick, setEffortPick] = createSignal<string | null>(null);
export const [busy, setBusy] = createSignal(false);

let nextId = 1;

export async function attach(paths: readonly string[]): Promise<void> {
  const sizes = await Promise.all(paths.map((p) => fsSize(p).catch(() => null)));
  setFiles((cur) => [
    ...cur,
    ...paths.map((path, i) => ({
      id: nextId++,
      path,
      name: basename(path),
      size: sizes[i],
      preview: mediaKind(path) === 'image' ? convertFileSrc(path) : undefined,
    })),
  ]);
}

export function detach(id: number): void {
  setFiles((cur) => cur.filter((f) => f.id !== id));
}

/** 세션이 만들어졌다: 글과 파일을 비운다. 고른 하니스·모델은 남긴다. */
export function clearDraft(): void {
  setPrompt('');
  setFiles([]);
}

/** 글과 파일을 되돌려 받은 것으로 바꾼다. */
export function replacePrompt(text: string, paths: readonly string[] = []): void {
  setFiles([]);
  setPrompt(text);
  if (paths.length > 0) void attach(paths);
}

export function pickHarness(next: Harness): void {
  if (next === harness()) return;
  setHarness(next);
  setModelPick(null);
  setEffortPick(null);
}
