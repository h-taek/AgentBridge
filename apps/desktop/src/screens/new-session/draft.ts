// 새 세션 화면이 쓰는 값. 화면이 사라졌다 다시 떠도(보드와 오가기) 쓰던 글·파일·고른 값이 남도록 모듈에 둔다.
// 제출이 끝나야 글과 파일이 비워진다.
import { createSignal } from 'solid-js';
import type { Harness } from '@agentbridge/ui/protocol';

export interface AttachedFile {
  id: number;
  file: File;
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

export function attach(list: File[]): void {
  setFiles((cur) => [
    ...cur,
    ...list.map((file) => ({
      id: nextId++,
      file,
      preview: file.type.startsWith('image/') ? URL.createObjectURL(file) : undefined,
    })),
  ]);
}

export function detach(id: number): void {
  setFiles((cur) => {
    const gone = cur.find((f) => f.id === id);
    if (gone?.preview) URL.revokeObjectURL(gone.preview);
    return cur.filter((f) => f.id !== id);
  });
}

/** 세션이 만들어졌다: 글과 파일을 비운다. 고른 하니스·모델은 남긴다. */
export function clearDraft(): void {
  for (const f of files()) if (f.preview) URL.revokeObjectURL(f.preview);
  setPrompt('');
  setFiles([]);
}

/** 파일은 다 지우고 글만 바꾼다(되돌려 받은 첫 지시에는 이미 저장한 파일의 @경로가 들어 있다). */
export function replacePrompt(text: string): void {
  for (const f of files()) if (f.preview) URL.revokeObjectURL(f.preview);
  setFiles([]);
  setPrompt(text);
}

export function pickHarness(next: Harness): void {
  if (next === harness()) return;
  setHarness(next);
  setModelPick(null);
  setEffortPick(null);
}
