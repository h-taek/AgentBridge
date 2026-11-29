// 모델표 파일(<저장소 루트>/model-scores.json) 읽기·쓰기와 CLI 인자 파싱 (0.10.0 spec/04 §2).
//
// CLI가 호스트를 거치지 않고 프로세스 간 잠금(withFileLock) 아래에서 직접 갱신한다.
// 깨지거나 모양이 다른 파일은 절대 덮어쓰지 않고 오류로 거절한다.

import { promises as fsp } from 'fs';
import { join } from 'path';
import { withFileLock } from './fileLock';

export const MODEL_SCORES_FILE = 'model-scores.json';

export function modelScoresPath(storageRoot: string): string {
  return join(storageRoot, MODEL_SCORES_FILE);
}

export type ModelScore = {
  coding?: number;
  reasoning?: number;
  agent?: number;
  priceIn?: number;
  priceOut?: number;
  note?: string;
  checkedAt: string;
};

export type ModelScores = Record<string, ModelScore>;

// 사용자가 정하는 등급. 위에서 아래로 frontier·smart·standard·light, off는 '쓰지 않음'. 점수 기록과 따로라 날짜가 없다.
export const MODEL_TIERS = ['frontier', 'smart', 'standard', 'light', 'off'] as const;
export type ModelTier = (typeof MODEL_TIERS)[number];
export type ModelTiers = Record<string, ModelTier>;

function isModelTier(v: unknown): v is ModelTier {
  return typeof v === 'string' && (MODEL_TIERS as readonly string[]).includes(v);
}

export type ModelScorePatch = {
  coding?: number;
  reasoning?: number;
  agent?: number;
  priceIn?: number;
  priceOut?: number;
  note?: string;
  tier?: ModelTier;
};

const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;
const NUMERIC_FIELDS = ['coding', 'reasoning', 'agent', 'priceIn', 'priceOut'] as const;
const ENTRY_KEYS = new Set<string>([
  'coding',
  'reasoning',
  'agent',
  'priceIn',
  'priceOut',
  'note',
  'checkedAt',
]);
const KNOWN_FLAGS = new Set<string>([
  '--coding',
  '--reasoning',
  '--agent',
  '--price',
  '--note',
  '--tier',
]);
// C0(0x00~0x1F, \r·\n·\t 포함), DEL(0x7F), C1(0x80~0x9F), 유니코드 줄 구분자(U+2028, U+2029)
const CONTROL_CHAR_RE = /[\u0000-\u001f\u007f-\u009f\u2028\u2029]/;

function isPlainObject(v: unknown): v is Record<string, unknown> {
  return typeof v === 'object' && v !== null && !Array.isArray(v);
}

function isValidScoreNumber(v: unknown): v is number {
  return typeof v === 'number' && Number.isFinite(v) && v >= 0;
}

function isValidDateString(v: unknown): v is string {
  if (typeof v !== 'string' || !DATE_RE.test(v)) return false;
  const [y, m, d] = v.split('-').map(Number);
  const dt = new Date(Date.UTC(y, m - 1, d));
  return dt.getUTCFullYear() === y && dt.getUTCMonth() === m - 1 && dt.getUTCDate() === d;
}

function setOwn<T>(target: Record<string, T>, id: string, value: T): void {
  Object.defineProperty(target, id, {
    value,
    enumerable: true,
    writable: true,
    configurable: true,
  });
}

export async function readModelScores(
  file: string,
): Promise<{ scores: ModelScores; tiers: ModelTiers; error?: string }> {
  const fail = (error: string) => ({ scores: {} as ModelScores, tiers: {} as ModelTiers, error });
  let raw: string;
  try {
    raw = await fsp.readFile(file, 'utf8');
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === 'ENOENT') {
      return { scores: {}, tiers: {} };
    }
    return fail(err instanceof Error ? err.message : String(err));
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch (err) {
    return fail(err instanceof Error ? err.message : String(err));
  }

  if (!isPlainObject(parsed)) {
    return fail('최상위가 객체가 아니다');
  }
  for (const key of Object.keys(parsed)) {
    if (key !== 'models' && key !== 'tiers') {
      return fail(`알 수 없는 최상위 칸: ${key}`);
    }
  }
  if (!isPlainObject(parsed.models)) {
    return fail('models가 객체가 아니다');
  }

  const scores: ModelScores = {};
  for (const [id, entry] of Object.entries(parsed.models)) {
    if (!id || CONTROL_CHAR_RE.test(id) || /\s/.test(id)) {
      return fail(`모델 id가 올바르지 않다: ${JSON.stringify(id)}`);
    }
    if (!isPlainObject(entry)) {
      return fail(`${id}: 항목이 객체가 아니다`);
    }
    for (const key of Object.keys(entry)) {
      if (!ENTRY_KEYS.has(key)) {
        return fail(`${id}: 알 수 없는 칸: ${key}`);
      }
    }
    for (const field of NUMERIC_FIELDS) {
      if (entry[field] !== undefined && !isValidScoreNumber(entry[field])) {
        return fail(`${id}.${field}: 0 이상의 유한한 숫자가 아니다`);
      }
    }
    if ((entry.priceIn === undefined) !== (entry.priceOut === undefined)) {
      return fail(`${id}: priceIn과 priceOut은 둘 다 있거나 둘 다 없어야 한다`);
    }
    if (entry.note !== undefined) {
      if (typeof entry.note !== 'string') {
        return fail(`${id}.note: 문자열이 아니다`);
      }
      if (CONTROL_CHAR_RE.test(entry.note)) {
        return fail(`${id}.note: 줄바꿈이나 제어 문자를 넣지 않는다`);
      }
    }
    if (!isValidDateString(entry.checkedAt)) {
      return fail(`${id}.checkedAt: YYYY-MM-DD 형식이 아니다`);
    }

    const clean: ModelScore = { checkedAt: entry.checkedAt };
    if (entry.coding !== undefined) clean.coding = entry.coding as number;
    if (entry.reasoning !== undefined) clean.reasoning = entry.reasoning as number;
    if (entry.agent !== undefined) clean.agent = entry.agent as number;
    if (entry.priceIn !== undefined && entry.priceOut !== undefined) {
      clean.priceIn = entry.priceIn as number;
      clean.priceOut = entry.priceOut as number;
    }
    if (entry.note !== undefined) clean.note = entry.note;
    setOwn(scores, id, clean);
  }

  const tiers: ModelTiers = {};
  if (parsed.tiers !== undefined) {
    if (!isPlainObject(parsed.tiers)) {
      return fail('tiers가 객체가 아니다');
    }
    for (const [id, tier] of Object.entries(parsed.tiers)) {
      if (!id || CONTROL_CHAR_RE.test(id) || /\s/.test(id)) {
        return fail(`tiers의 모델 id가 올바르지 않다: ${JSON.stringify(id)}`);
      }
      if (!isModelTier(tier)) {
        return fail(`tiers.${id}: 등급은 ${MODEL_TIERS.join('·')} 중 하나다`);
      }
      setOwn(tiers, id, tier);
    }
  }

  return { scores, tiers };
}

function requireFlagValue(args: string[], index: number, flag: string): string {
  const v = args[index + 1];
  if (v === undefined || v.startsWith('--')) {
    throw new Error(`${flag}에 값이 없다`);
  }
  return v;
}

function parseNonNegativeNumber(raw: string, label: string): number {
  const trimmed = raw.trim();
  if (!trimmed) {
    throw new Error(`${label}에 숫자가 온다`);
  }
  const n = Number(trimmed);
  if (!Number.isFinite(n) || n < 0) {
    throw new Error(`${label}에는 0 이상의 숫자가 온다: ${raw}`);
  }
  return n;
}

export function parseModelScoreArgs(args: string[]): { id: string; patch: ModelScorePatch } {
  const id = args[0];
  if (!id || id.startsWith('--')) {
    throw new Error('모델 id가 없다');
  }
  if (CONTROL_CHAR_RE.test(id)) {
    throw new Error('모델 id에 줄바꿈이나 제어 문자를 넣지 않는다');
  }
  if (/\s/.test(id)) {
    throw new Error(`모델 id에 공백을 넣지 않는다: ${id}`);
  }

  const patch: ModelScorePatch = {};
  const seen = new Set<string>();
  for (let i = 1; i < args.length; i++) {
    const tok = args[i];
    if (!tok.startsWith('--')) {
      throw new Error(`알 수 없는 인자: ${tok}`);
    }
    if (!KNOWN_FLAGS.has(tok)) {
      throw new Error(`알 수 없는 옵션: ${tok}`);
    }
    if (seen.has(tok)) {
      throw new Error(`${tok}은 두 번 적지 않는다`);
    }
    seen.add(tok);
    switch (tok) {
      case '--coding': {
        patch.coding = parseNonNegativeNumber(requireFlagValue(args, i, tok), tok);
        i++;
        break;
      }
      case '--reasoning': {
        patch.reasoning = parseNonNegativeNumber(requireFlagValue(args, i, tok), tok);
        i++;
        break;
      }
      case '--agent': {
        patch.agent = parseNonNegativeNumber(requireFlagValue(args, i, tok), tok);
        i++;
        break;
      }
      case '--price': {
        const raw = requireFlagValue(args, i, tok);
        i++;
        const parts = raw.split('/');
        if (parts.length !== 2) {
          throw new Error(`--price는 입력/출력 형식이다: ${raw}`);
        }
        patch.priceIn = parseNonNegativeNumber(parts[0], '--price 입력');
        patch.priceOut = parseNonNegativeNumber(parts[1], '--price 출력');
        break;
      }
      case '--note': {
        const note = requireFlagValue(args, i, tok);
        i++;
        if (CONTROL_CHAR_RE.test(note)) {
          throw new Error('--note에 줄바꿈이나 제어 문자를 넣지 않는다');
        }
        patch.note = note;
        break;
      }
      case '--tier': {
        const tier = requireFlagValue(args, i, tok);
        i++;
        if (!isModelTier(tier)) {
          throw new Error(`--tier는 ${MODEL_TIERS.join('·')} 중 하나다: ${tier}`);
        }
        patch.tier = tier;
        break;
      }
    }
  }

  if (Object.keys(patch).length === 0) {
    throw new Error('적을 값이 하나도 없다 (--coding --reasoning --agent --price --note --tier 중 하나 이상)');
  }

  return { id, patch };
}

export async function setModelScore(
  storageRoot: string,
  id: string,
  patch: ModelScorePatch,
  today: string,
): Promise<string> {
  if (!id || CONTROL_CHAR_RE.test(id) || /\s/.test(id)) {
    throw new Error(`모델 id가 올바르지 않다: ${JSON.stringify(id)}`);
  }
  if (!isValidDateString(today)) {
    throw new Error(`날짜는 YYYY-MM-DD 형식이다: ${today}`);
  }
  for (const field of NUMERIC_FIELDS) {
    if (patch[field] !== undefined && !isValidScoreNumber(patch[field])) {
      throw new Error(`${field}에는 0 이상의 유한한 숫자가 온다`);
    }
  }
  if ((patch.priceIn === undefined) !== (patch.priceOut === undefined)) {
    throw new Error('priceIn과 priceOut은 둘 다 주거나 둘 다 비운다');
  }
  if (patch.tier !== undefined && !isModelTier(patch.tier)) {
    throw new Error(`tier는 ${MODEL_TIERS.join('·')} 중 하나다`);
  }
  if (patch.note !== undefined) {
    if (typeof patch.note !== 'string') {
      throw new Error('note는 문자열이다');
    }
    if (CONTROL_CHAR_RE.test(patch.note)) {
      throw new Error('note에 줄바꿈이나 제어 문자를 넣지 않는다');
    }
  }

  return withFileLock(storageRoot, async () => {
    const file = modelScoresPath(storageRoot);
    const { scores, tiers, error } = await readModelScores(file);
    if (error) {
      throw new Error(`모델표 파일을 읽지 못해 쓰지 않는다: ${file} (${error})`);
    }

    // 등급만 적으면 점수 기록도 그 날짜도 건드리지 않는다.
    const hasScoreFields =
      NUMERIC_FIELDS.some((f) => patch[f] !== undefined) || patch.note !== undefined;
    if (patch.tier === undefined || hasScoreFields) {
      const prev: ModelScore = Object.prototype.hasOwnProperty.call(scores, id)
        ? scores[id]
        : { checkedAt: today };
      const next: ModelScore = { ...prev, checkedAt: today };

      if (patch.coding !== undefined) next.coding = patch.coding;
      if (patch.reasoning !== undefined) next.reasoning = patch.reasoning;
      if (patch.agent !== undefined) next.agent = patch.agent;
      if (patch.priceIn !== undefined && patch.priceOut !== undefined) {
        next.priceIn = patch.priceIn;
        next.priceOut = patch.priceOut;
      }
      if (patch.note !== undefined) {
        if (patch.note === '') delete next.note;
        else next.note = patch.note;
      }
      setOwn(scores, id, next);
    }
    if (patch.tier !== undefined) setOwn(tiers, id, patch.tier);

    const tmp = `${file}.${process.pid}.${Date.now()}.${Math.random().toString(36).slice(2, 8)}.tmp`;
    try {
      await fsp.writeFile(tmp, JSON.stringify(Object.keys(tiers).length > 0 ? { models: scores, tiers } : { models: scores }, null, 2) + '\n', 'utf8');
      await fsp.rename(tmp, file);
    } catch (err) {
      await fsp.rm(tmp, { force: true }).catch(() => {});
      throw err;
    }

    const scoreText = patch.tier === undefined || hasScoreFields ? `${id} 기록 (확인 ${today})` : id;
    return patch.tier === undefined ? scoreText : `${scoreText} 등급 ${patch.tier}`;
  });
}
