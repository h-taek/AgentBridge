// 새 세션 화면의 순수 로직: 모델 목록 나누기·고른 값 풀기·첫 지시 만들기·제출 순서. 화면과 core·store는 deps로 받는다.
import type { Harness, ModelRow } from '@agentbridge/ui/protocol';
import type { PendingSession } from '../../state/model';

export const HARNESSES: readonly Harness[] = ['claude', 'codex', 'agy'];
export const HARNESS_NAME: Record<Harness, string> = { claude: 'Claude', codex: 'Codex', agy: 'Antigravity' };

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

export interface SubmitFile {
  name: string;
  /** 파일 내용(base64). */
  read(): Promise<string>;
}

export interface SubmitInput {
  folder: string;
  text: string;
  files: readonly SubmitFile[];
  harness: Harness;
  model?: string;
  effort?: string;
}

export interface SubmitDeps {
  isOpen(path: string): boolean;
  openWorkspace(path: string): void;
  /** 그 워크스페이스의 id가 정해질 때까지 기다린다. 막혀서 닫혔거나 시한을 넘기면 null. */
  workspaceId(path: string): Promise<string | null>;
  saveAttachment(workspaceId: string, name: string, dataBase64: string): Promise<string>;
  /** 세션 탭을 열고 그 탭의 id를 돌려준다. */
  startSession(path: string, pending: PendingSession): string;
}

export type SubmitResult = { ok: true; tabId: string } | { ok: false; step: 'workspace' | 'attachment'; message: string };

/**
 * 제출 순서(계획 D3.2): 새 폴더면 워크스페이스를 연 뒤 id를 받고, 그 id로 파일을 저장하고, 경로를 넣은 첫 지시로 세션을 시작한다.
 * 어느 단계가 실패하면 세션을 시작하지 않는다.
 */
export async function runSubmit(deps: SubmitDeps, input: SubmitInput): Promise<SubmitResult> {
  const open = deps.isOpen(input.folder);
  if (!open) deps.openWorkspace(input.folder);
  const paths: string[] = [];
  if (!open || input.files.length > 0) {
    const id = await deps.workspaceId(input.folder);
    if (id === null) return { ok: false, step: 'workspace', message: input.folder };
    for (const f of input.files) {
      try {
        paths.push(await deps.saveAttachment(id, f.name, await f.read()));
      } catch (e) {
        return { ok: false, step: 'attachment', message: `${f.name}: ${e instanceof Error ? e.message : String(e)}` };
      }
    }
  }
  const tabId = deps.startSession(input.folder, {
    harness: input.harness,
    model: input.model,
    effort: input.effort,
    prompt: composePrompt(input.text, paths),
  });
  return { ok: true, tabId };
}

/** core가 받는 한 줄의 상한(spec/03 5.1절)에서 요청의 나머지 64KiB를 뺀 base64 원본 크기. 넘는 줄을 보내면 core가 연결을 닫는다. */
export const MAX_ATTACHMENT_BYTES = Math.floor(((16 * 1024 * 1024 - 64 * 1024) / 4) * 3);

/** 이름표에 보일 크기: 1MB 아래는 KB, 이상은 소수 한 자리 MB. */
export function formatSize(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}
