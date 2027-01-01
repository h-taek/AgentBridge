// 새 세션 화면의 순수 로직: 모델 목록 나누기·고른 값 풀기·첫 지시 만들기·제출 순서. 화면과 core·store는 deps로 받는다.
import { isImage } from '@ergane/ui/mention';
import type { Harness, ModelRow } from '@ergane/ui/protocol';
import type { PendingSession } from '../../state/model';

export const HARNESSES: readonly Harness[] = ['claude', 'codex', 'agy', 'opencode', 'hermes'];
export const HARNESS_NAME: Record<Harness, string> = { claude: 'Claude', codex: 'Codex', agy: 'Antigravity', opencode: 'OpenCode', hermes: 'Hermes' };
/** 하니스 표시 이름. 모르는 하니스(새 core가 더한 값)는 받은 값 그대로(spec/03 2.2절). */
export const harnessName = (h: string): string => HARNESS_NAME[h as Harness] ?? h;

/** 모델표에서 `off`로 한 모델은 '더 많은 모델'에만 나온다(spec/02 6.2절). 표에 없는 모델은 앞 목록이다. */
export function splitModels(rows: readonly ModelRow[]): { main: ModelRow[]; more: ModelRow[] } {
  return { main: rows.filter((r) => r.tier !== 'off'), more: rows.filter((r) => r.tier === 'off') };
}

/** 모델이 지원하는 effort 중 처음 쓸 값. 목록은 낮은 순이다. 없으면 undefined. */
export function defaultEffort(efforts: readonly string[]): string | undefined {
  if (efforts.length === 0) return undefined;
  return efforts.includes('high') ? 'high' : efforts[efforts.length - 1];
}

export interface Resolved {
  model?: ModelRow;
  effort?: string;
}

/**
 * 사용자가 고른 모델·effort를 모델 목록에 맞춰 푼다. 모델을 고르지 않았으면(또는 목록에 없으면) 아무것도 정하지 않는다 —
 * 세션은 모델·effort 없이 열려 하니스 자체 설정으로 돈다. 모델을 골랐을 때만 effort가 정해지고, 고른 effort를 그 모델이
 * 지원하지 않으면 처음 쓸 값으로 돌아간다.
 */
export function resolvePick(rows: readonly ModelRow[], modelId: string | null, effort: string | null): Resolved {
  const model = modelId === null ? undefined : rows.find((r) => r.id === modelId);
  if (!model) return {};
  return { model, effort: effort !== null && model.efforts.includes(effort) ? effort : defaultEffort(model.efforts) };
}

/** 공백이 있는 경로만 큰따옴표로 감싼다(익스텐션 세션 화면의 @ 멘션과 같다). */
function quoteMention(path: string): string {
  return /\s/.test(path) ? `"${path.replace(/"/g, '\\"')}"` : path;
}

/** 첫 지시: 쓴 글 뒤에 붙인 파일을 `@경로`로 잇는다. 글이 없으면 멘션만이다. */
export function composePrompt(text: string, paths: readonly string[]): string {
  const body = text.trimEnd();
  const mentions = paths.map((p) => `@${quoteMention(p)}`).join(' ');
  if (!mentions) return body;
  return body ? `${body}\n\n${mentions}` : mentions;
}

/** 첫 지시(spec/02 6.2절)와, 그것에 실어 보낼 파일. */
export function firstPrompt(harness: Harness, text: string, paths: readonly string[]): { prompt?: string; files?: string[] } {
  // codex는 첫 지시의 `@경로` 그림을 붙이지 않아 따로 보낸다. 그 인자(`--image`)는 값을 쉼표에서 자르므로 쉼표가 든 경로는
  // 글에 남긴다.
  const images = harness === 'codex' ? paths.filter((p) => isImage(p) && !p.includes(',')) : [];
  const prompt = composePrompt(text, paths.filter((p) => !images.includes(p)));
  // opencode는 글 속 `@경로`를 파일로 읽지 않는다. 내용을 따로 싣는다.
  const files = harness === 'opencode' ? [...paths] : images;
  return { ...(prompt ? { prompt } : {}), ...(files.length > 0 ? { files } : {}) };
}

export interface SubmitInput {
  folder: string;
  text: string;
  /** 붙인 파일의 원래 경로. */
  files: readonly string[];
  harness: Harness;
  model?: string;
  effort?: string;
}

export interface SubmitDeps {
  isOpen(path: string): boolean;
  openWorkspace(path: string): void;
  /** 그 워크스페이스의 id가 정해질 때까지 기다린다. 막혀서 닫혔거나 시한을 넘기면 null. */
  workspaceId(path: string): Promise<string | null>;
  /** 세션 탭을 열고 그 탭의 id를 돌려준다. */
  startSession(path: string, pending: PendingSession): string;
}

export type SubmitResult = { ok: true; tabId: string } | { ok: false; step: 'workspace'; message: string };

/**
 * 제출 순서: 새 폴더면 워크스페이스를 연 뒤 id가 정해질 때까지 기다리고 세션을 시작한다. 붙인 파일은 원래 경로로 첫 지시에 실리고(`firstPrompt`),
 * 세션 id를 받은 뒤 세션 탭이 첨부로 복사한다(spec/02 6.2절). 폴더가 막히면 세션을 시작하지 않는다.
 */
export async function runSubmit(deps: SubmitDeps, input: SubmitInput): Promise<SubmitResult> {
  if (!deps.isOpen(input.folder)) {
    deps.openWorkspace(input.folder);
    if ((await deps.workspaceId(input.folder)) === null) return { ok: false, step: 'workspace', message: input.folder };
  }
  const tabId = deps.startSession(input.folder, {
    harness: input.harness,
    model: input.model,
    effort: input.effort,
    prompt: input.text,
    ...(input.files.length > 0 ? { files: [...input.files] } : {}),
  });
  return { ok: true, tabId };
}

/** 이름표에 보일 크기: 1MB 아래는 KB, 이상은 소수 한 자리 MB. */
export function formatSize(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}
