// 하니스별 모델·effort 표 파싱과 조합 (0.8.0 spec/06 §1·§2).
//
// 모델 목록은 저장해 두지 않고 부를 때마다 각 하니스에서 새로 받는다.
// 이 모듈은 파싱·동시 조회 조합·텍스트 렌더링만 맡고, 실제 프로세스 실행은 호스트(익스텐션)에 둔다.

import type { CliKind } from './shared/cli';
import type { UsageSnapshot, UsageWindow } from './shared/usage';
import type { ModelScore, ModelScores, ModelTier } from './modelScores';

// efforts가 빈 배열이면 effort 없음. aliases는 같은 모델을 가리키는 별칭(claude만 채운다).
export type ModelRow = { name: string; efforts: string[]; aliases: string[] };
export type HarnessTable = { harness: CliKind; rows: ModelRow[] } | { harness: CliKind; error: string };
export type HarnessRunner = (harness: CliKind, signal: AbortSignal) => Promise<unknown>;

export const MODEL_LOOKUP_TIMEOUT_MS = 15_000;

const AGY_EFFORT_SUFFIXES = ['minimal', 'low', 'medium', 'high', 'xhigh', 'max', 'ultra'] as const;

function asRecord(v: unknown): Record<string, unknown> | null {
  return typeof v === 'object' && v !== null && !Array.isArray(v)
    ? (v as Record<string, unknown>)
    : null;
}

function extractClaudeModels(controlResponse: unknown): unknown[] | null {
  if (Array.isArray(controlResponse)) return controlResponse;
  const root = asRecord(controlResponse);
  if (!root) return null;

  // control_response 봉투 오류 응답 검사
  const topResp = asRecord(root.response);
  if (root.subtype === 'error') {
    throw new Error(typeof root.error === 'string' && root.error ? root.error : 'claude list_models 오류');
  }
  if (topResp?.subtype === 'error') {
    throw new Error(
      typeof topResp.error === 'string' && topResp.error ? topResp.error : 'claude list_models 오류',
    );
  }

  const innerResp = asRecord(topResp?.response);
  if (Array.isArray(innerResp?.models)) return innerResp.models;
  if (Array.isArray(topResp?.models)) return topResp.models;
  if (Array.isArray(root.models)) return root.models;
  return null;
}

/**
 * claude `list_models` 제어 응답을 모델 행 목록으로 바꾼다. `default` 행은 제외한다.
 * 이름은 전체 id(`resolvedModel`)다. 별칭 행(`opus` 등)은 전체 id 행에 합치고 같은 id는 한 행이다.
 * 전체 id를 알 수 없는 행(`resolvedModel`이 없고 `value`가 `claude-`로 시작하지 않음)은 뺀다.
 */
export function parseClaudeModels(controlResponse: unknown): ModelRow[] {
  const rawModels = extractClaudeModels(controlResponse);
  if (!rawModels) {
    throw new Error('claude 응답 형식이 다르다');
  }

  const rows: ModelRow[] = [];
  const byName = new Map<string, ModelRow>();
  for (const item of rawModels) {
    const rec = asRecord(item);
    if (!rec || typeof rec.value !== 'string' || !rec.value) continue;
    if (rec.value === 'default') continue;

    const resolved = typeof rec.resolvedModel === 'string' && rec.resolvedModel ? rec.resolvedModel : null;
    if (!resolved && !rec.value.startsWith('claude-')) continue;
    const name = resolved ?? rec.value;

    const existing = byName.get(name);
    if (existing) {
      if (rec.value !== name && !existing.aliases.includes(rec.value)) existing.aliases.push(rec.value);
      continue;
    }

    const efforts =
      rec.supportsEffort === true && Array.isArray(rec.supportedEffortLevels)
        ? rec.supportedEffortLevels.filter((e): e is string => typeof e === 'string' && e.length > 0)
        : [];
    const row: ModelRow = { name, efforts, aliases: rec.value !== name ? [rec.value] : [] };
    byName.set(name, row);
    rows.push(row);
  }
  return rows;
}

function extractCodexPageData(page: unknown): unknown[] | null {
  const rec = asRecord(page);
  if (!rec) return null;
  if (rec.error !== undefined) {
    const errRec = asRecord(rec.error);
    const msg = errRec && typeof errRec.message === 'string' ? errRec.message : 'codex model/list 오류';
    throw new Error(msg);
  }
  const result = asRecord(rec.result);
  if (Array.isArray(result?.data)) return result.data;
  if (Array.isArray(rec.data)) return rec.data;
  return null;
}

/** codex app-server `model/list` 쪽 배열을 모델 행 목록으로 바꾼다. */
export function parseCodexModels(pages: unknown[]): ModelRow[] {
  if (!Array.isArray(pages)) {
    throw new Error('codex 응답 형식이 배열이 아니다');
  }

  const rows: ModelRow[] = [];
  const seen = new Set<string>();
  for (const page of pages) {
    const data = extractCodexPageData(page);
    if (!data) {
      throw new Error('codex model/list 응답 형식이 다르다');
    }
    for (const item of data) {
      const rec = asRecord(item);
      if (!rec || typeof rec.model !== 'string' || !rec.model) continue;
      if (seen.has(rec.model)) continue;
      seen.add(rec.model);

      const efforts = Array.isArray(rec.supportedReasoningEfforts)
        ? rec.supportedReasoningEfforts
            .map((e) => asRecord(e)?.reasoningEffort)
            .filter((e): e is string => typeof e === 'string' && e.length > 0)
        : [];
      rows.push({ name: rec.model, efforts, aliases: [] });
    }
  }
  return rows;
}

function splitAgySuffix(id: string): { base: string; effort: string | null } {
  for (const suffix of AGY_EFFORT_SUFFIXES) {
    const tail = `-${suffix}`;
    if (id.endsWith(tail) && id.length > tail.length) {
      return { base: id.slice(0, -tail.length), effort: suffix };
    }
  }
  return { base: id, effort: null };
}

/** `agy models` stdout(`<id>\t<표시 이름>`)을 기본 모델 이름과 effort 목록으로 묶는다. */
export function parseAgyModels(stdout: string): ModelRow[] {
  if (typeof stdout !== 'string') {
    throw new Error('agy 출력 형식이 문자열이 아니다');
  }

  const grouped = new Map<string, string[]>();
  const lines = stdout.split(/\r?\n/);
  let nonEmptyCount = 0;

  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line) continue;
    nonEmptyCount += 1;

    const tab = line.indexOf('\t');
    if (tab <= 0) continue;
    const id = line.slice(0, tab).trim();
    if (!id || /\s/.test(id)) continue;

    const { base, effort } = splitAgySuffix(id);
    let list = grouped.get(base);
    if (!list) {
      list = [];
      grouped.set(base, list);
    }
    if (effort && !list.includes(effort)) {
      list.push(effort);
    }
  }

  if (grouped.size === 0 && nonEmptyCount > 0) {
    throw new Error('agy models 출력 형식이 다르다');
  }

  // agy는 같은 모델의 effort 꼬리를 낮은 순으로 늘어놓지 않는다(실측: high·medium·low). 낮은 순으로 맞춘다.
  const rank = (e: string): number => AGY_EFFORT_SUFFIXES.indexOf(e as (typeof AGY_EFFORT_SUFFIXES)[number]);
  return Array.from(grouped.entries(), ([name, efforts]) => ({
    name,
    efforts: [...efforts].sort((a, b) => rank(a) - rank(b)),
    aliases: [],
  }));
}

function parseForHarness(harness: CliKind, raw: unknown): ModelRow[] {
  switch (harness) {
    case 'claude':
      return parseClaudeModels(raw);
    case 'codex':
      if (!Array.isArray(raw)) throw new Error('codex 응답 형식이 배열이 아니다');
      return parseCodexModels(raw);
    case 'agy':
      if (typeof raw !== 'string') throw new Error('agy 출력 형식이 문자열이 아니다');
      return parseAgyModels(raw);
  }
}

function formatTimeoutLabel(timeoutMs: number): string {
  return timeoutMs >= 1000 && timeoutMs % 1000 === 0
    ? `${timeoutMs / 1000}초`
    : `${timeoutMs}ms`;
}

async function lookupOne(
  harness: CliKind,
  run: HarnessRunner,
  timeoutMs: number,
): Promise<HarnessTable> {
  const controller = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;

  const timeoutPromise = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      controller.abort();
      reject(new Error(`${formatTimeoutLabel(timeoutMs)} 시간 초과`));
    }, timeoutMs);
    timer.unref?.();
  });

  try {
    const runPromise = Promise.resolve().then(() => run(harness, controller.signal));
    // 시한 초과로 race가 먼저 끝나도 뒤늦게 reject될 때 미처리 거부 경고가 나지 않게 흡수한다.
    runPromise.catch(() => {});
    const raw = await Promise.race([runPromise, timeoutPromise]);
    const rows = parseForHarness(harness, raw);
    if (rows.length === 0) {
      return { harness, error: '모델 목록이 비어 있다' };
    }
    return { harness, rows };
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    return { harness, error: msg || '알 수 없는 오류' };
  } finally {
    if (timer) clearTimeout(timer);
  }
}

/** 주어진 하니스들의 모델·effort 표를 동시에 조회해 만든다. 하나가 실패해도 나머지는 반환한다. */
export function buildModelTable(
  harnesses: CliKind[],
  run: HarnessRunner,
  opts: { timeoutMs?: number } = {},
): Promise<HarnessTable[]> {
  const timeoutMs = opts.timeoutMs ?? MODEL_LOOKUP_TIMEOUT_MS;
  return Promise.all(harnesses.map((h) => lookupOne(h, run, timeoutMs)));
}

export type ModelTableContext = {
  usage?: Partial<Record<CliKind, UsageSnapshot>>;
  scores?: ModelScores;
  tiers?: Record<string, ModelTier>;
  scoresError?: string;
  /** 사용량이 언제 받은 값인지 적을 기준 시각. 없으면 적지 않는다. */
  now?: number;
};

// 이보다 오래된 사용량이면 머리줄에 받은 지 몇 분인지 적는다. 사용량 저장소가 다시 받지 않는 간격과 같다.
const USAGE_STALE_MS = 60_000;

// llm-stats 약관의 출처 표기 조건이라 표가 하나라도 그려지면 늘 싣는다.
const SOURCE_LINE = '코딩·추론·에이전트·가격: llm-stats.com (https://llm-stats.com)';
const GROUP_LABELS = { gemini: 'Gemini 묶음', '3p': 'Claude·GPT 묶음' } as const;

function isWideCodePoint(cp: number): boolean {
  return (
    (cp >= 0x1100 && cp <= 0x115f) ||
    (cp >= 0x2e80 && cp <= 0xa4cf) ||
    (cp >= 0xac00 && cp <= 0xd7a3) ||
    (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0xfe30 && cp <= 0xfe6f) ||
    (cp >= 0xff00 && cp <= 0xff60) ||
    (cp >= 0xffe0 && cp <= 0xffe6) ||
    (cp >= 0x20000 && cp <= 0x3fffd)
  );
}

/** 화면 폭: 한글·한자·전각 문자는 두 칸, 나머지는 한 칸. */
function displayWidth(text: string): number {
  let width = 0;
  for (const ch of text) width += isWideCodePoint(ch.codePointAt(0)!) ? 2 : 1;
  return width;
}

function padDisplay(text: string, width: number): string {
  return text + ' '.repeat(Math.max(0, width - displayWidth(text)));
}

// 모델 id가 toString·constructor여도 상속 속성을 집지 않게 자기 키로만 찾는다.
function ownScore(scores: ModelScores, id: string): ModelScore | undefined {
  return Object.prototype.hasOwnProperty.call(scores, id) ? scores[id] : undefined;
}

const NO_TIER_LABEL = '등급 없음';

function ownTier(tiers: Record<string, ModelTier>, id: string): ModelTier | undefined {
  return Object.prototype.hasOwnProperty.call(tiers, id) ? tiers[id] : undefined;
}

function hasAnyScore(s: ModelScore | undefined): s is ModelScore {
  return (
    s !== undefined &&
    [s.coding, s.reasoning, s.agent, s.priceIn, s.priceOut].some((v) => typeof v === 'number')
  );
}

function pad2(n: number): string {
  return String(n).padStart(2, '0');
}

function formatMonthDay(checkedAt: string): string {
  const m = /^\d{4}-(\d{2})-(\d{2})$/.exec(checkedAt);
  return m ? `${m[1]}/${m[2]}` : checkedAt;
}

// 점수 칸의 축들. 행마다 자릿수가 달라도 축끼리 세로로 맞추도록 따로 돌려준다.
function scoreParts(s: ModelScore): string[] {
  const axis = (label: string, v: number | undefined): string =>
    typeof v === 'number' ? `${label} ${v}` : `${label} 없음`;
  const price =
    typeof s.priceIn === 'number' && typeof s.priceOut === 'number'
      ? `가격 $${s.priceIn} / $${s.priceOut}`
      : '가격 없음';
  return [
    axis('코딩', s.coding),
    axis('추론', s.reasoning),
    axis('에이전트', s.agent),
    price,
    `확인 ${formatMonthDay(s.checkedAt)}`,
  ];
}

function windowText(w: UsageWindow): string {
  const label = w.id === 'session' ? '5시간' : '주간';
  const left = `${label} ${Math.round(100 - w.usedPercent)}% 남음`;
  if (w.resetsAt === null) return left;
  const d = new Date(w.resetsAt);
  const at =
    w.id === 'session'
      ? `${pad2(d.getHours())}:${pad2(d.getMinutes())}`
      : `${pad2(d.getMonth() + 1)}/${pad2(d.getDate())}`;
  return `${left} (${at} 초기화)`;
}

function windowsText(windows: UsageWindow[]): string {
  return windows.map(windowText).join(' · ');
}

function usageLines(snap: UsageSnapshot | undefined): string[] {
  if (!snap) return [];
  if (snap.groups) {
    const groups = snap.groups.filter((g) => g.windows.length > 0);
    const labelWidth = Math.max(0, ...groups.map((g) => displayWidth(GROUP_LABELS[g.id]))) + 2;
    return groups.map((g) => `   ${padDisplay(GROUP_LABELS[g.id], labelWidth)}${windowsText(g.windows)}`);
  }
  return snap.windows.length > 0 ? [`   ${windowsText(snap.windows)}`] : [];
}

function headerLine(harness: CliKind, snap: UsageSnapshot | undefined, now?: number): string {
  const plan = snap?.planName ? snap.planName.charAt(0).toUpperCase() + snap.planName.slice(1) : '';
  const head = plan ? `## ${harness} — ${plan}` : `## ${harness}`;
  if (!snap || now === undefined || now - snap.fetchedAt < USAGE_STALE_MS) return head;
  return `${head} (사용량은 ${Math.floor((now - snap.fetchedAt) / 60_000)}분 전 값)`;
}

/** 모델 표를 spec/04 §3 형식의 텍스트로 그린다. */
export function renderModelTable(tables: HarnessTable[], ctx: ModelTableContext = {}): string {
  const scores: ModelScores = ctx.scoresError ? {} : (ctx.scores ?? {});
  const tiers: Record<string, ModelTier> = ctx.scoresError ? {} : (ctx.tiers ?? {});
  const noteIds: string[] = [];

  const blocks = tables.map((table) => {
    const snap = ctx.usage?.[table.harness];
    const lines = [headerLine(table.harness, snap, ctx.now), ...usageLines(snap), ''];
    if ('error' in table) {
      lines.push(`  조회 실패 (${table.error})`);
      return lines.join('\n');
    }

    const parts = table.rows.map((r) => {
      const score = ownScore(scores, r.name);
      if (typeof score?.note === 'string' && score.note !== '' && !noteIds.includes(r.name)) {
        noteIds.push(r.name);
      }
      return hasAnyScore(score) ? scoreParts(score) : null;
    });
    const partWidths: number[] = [];
    for (const p of parts) p?.forEach((t, k) => { partWidths[k] = Math.max(partWidths[k] ?? 0, displayWidth(t)); });
    const cells = parts.map((p) =>
      p ? p.map((t, k) => (k < p.length - 1 ? padDisplay(t, partWidths[k]!) : t)).join('   ') : '표에 없음',
    );
    const tierTexts = table.rows.map((r) => ownTier(tiers, r.name) ?? NO_TIER_LABEL);
    const tierWidth = Math.max(...tierTexts.map(displayWidth)) + 2;
    const nameWidth = Math.max(...table.rows.map((r) => displayWidth(r.name))) + 2;
    const cellWidth = Math.max(...cells.map(displayWidth));
    table.rows.forEach((r, i) => {
      const effortText = r.efforts.length > 0 ? `effort ${r.efforts.join(' ')}` : '(effort 없음)';
      lines.push(
        `  ${padDisplay(r.name, nameWidth)}${padDisplay(tierTexts[i]!, tierWidth)}${padDisplay(cells[i]!, cellWidth)}   ${effortText}`,
      );
    });
    return lines.join('\n');
  });

  const out = [blocks.join('\n\n')];
  if (tables.some((t) => 'rows' in t)) {
    const foot = [SOURCE_LINE];
    if (ctx.scoresError) foot.unshift(`모델표를 읽지 못했다 (${ctx.scoresError})`);
    out.push(foot.join('\n'));
    if (noteIds.length > 0) {
      const idWidth = Math.max(...noteIds.map(displayWidth)) + 2;
      out.push(
        [
          '비고',
          ...noteIds.map((id) => {
            const s = ownScore(scores, id)!;
            return `  ${padDisplay(id, idWidth)}${s.note}. 확인 ${s.checkedAt}.`;
          }),
        ].join('\n'),
      );
    }
  }
  return out.join('\n\n');
}

/**
 * `agent start`가 받은 하니스별 모델·effort를 조회한 표에 대어 검사하고 거절 문구 목록을 반환한다.
 * 빈 배열이면 모두 통과한 것이다.
 */
export function validateModelSelections(
  models: Partial<Record<CliKind, string>>,
  efforts: Partial<Record<CliKind, string>>,
  tables: HarnessTable[],
): string[] {
  const errors: string[] = [];

  for (const [harness, effort] of Object.entries(efforts) as [CliKind, string | undefined][]) {
    if (effort !== undefined && !models[harness]) {
      errors.push(`${harness}에 --effort만 있다. --model과 함께 쓴다`);
    }
  }

  for (const [harness, model] of Object.entries(models) as [CliKind, string | undefined][]) {
    if (model === undefined) continue;
    const effort = efforts[harness];
    const table = tables.find((t) => t.harness === harness);
    if (!table) {
      errors.push(`${harness}의 모델 목록을 받지 못해 검사할 수 없다 (조회 결과 없음)`);
      continue;
    }
    if ('error' in table) {
      errors.push(`${harness}의 모델 목록을 받지 못해 검사할 수 없다 (${table.error})`);
      continue;
    }

    const row = table.rows.find((r) => r.name === model);
    if (!row) {
      const aliased = table.rows.find((r) => r.aliases.includes(model));
      if (aliased) {
        errors.push(`${harness}의 ${model}는 별칭이다. ${aliased.name}로 쓴다`);
        continue;
      }
      const available = table.rows.map((r) => r.name).join(', ');
      errors.push(
        `${harness}에 ${model} 모델이 없다. 받는 모델: ${available}. 전체는 agent models로 본다`,
      );
      continue;
    }

    if (row.efforts.length === 0) {
      if (effort !== undefined) {
        errors.push(`${harness}의 ${model}은 effort를 받지 않는다`);
      }
      continue;
    }

    if (effort === undefined) {
      errors.push(`${harness}의 ${model}에 --effort가 없다. 받는 값: ${row.efforts.join(' ')}`);
      continue;
    }

    if (!row.efforts.includes(effort)) {
      errors.push(
        `${harness}의 ${model}은 --effort ${effort}를 받지 않는다. 받는 값: ${row.efforts.join(' ')}. 전체는 agent models로 본다`,
      );
    }
  }

  return errors;
}
