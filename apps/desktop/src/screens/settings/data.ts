// 설정 화면의 자료 층. 앱 저장소(화면 설정)와 core(core 동작 설정·설치·모델표·사용량)를 읽고 쓴다.
// 쓰기는 앱 저장소만 직렬화한다(같은 파일을 두 번 읽고 쓰면 한쪽 값이 사라지므로). core 쓰기는 core가 순서를 정한다.
import { createSignal } from 'solid-js';
import { renderText } from '@ergane/ui/messages';
import type {
  Harness,
  HarnessInstallInfo,
  HarnessModels,
  InstallStatusResult,
  ModelTier,
  RequestParams,
  RequestResult,
  SettingsError,
  SettingsPatch,
  SettingsValues,
  UsageSnapshot,
} from '@ergane/ui/protocol';
import { isStoreBlocked, readAppSettings, writeAppSettings } from '../../app_store/api';
import { DEFAULT_APP_SETTINGS, type AppSettings } from '../../app_store/files';
import { on, onReady, request, type PublicMethod } from '../../core/client';
import { LOCAL, type Device } from '../../core/ref';
import { language, t } from '../../i18n';

export const [app, setApp] = createSignal<AppSettings>(DEFAULT_APP_SETTINGS);
export const [coreValues, setCoreValues] = createSignal<SettingsValues | null>(null);
export const [coreErrors, setCoreErrors] = createSignal<SettingsError[]>([]);
export const [coreFailure, setCoreFailure] = createSignal<string | null>(null);
/** 이번 화면 열기에서 core 설정을 끝까지 읽었는가. 열 때 비우고, 읽기가 성공해야 참이 된다. */
export const [coreReady, setCoreReady] = createSignal(false);
export const [install, setInstall] = createSignal<InstallStatusResult | null>(null);
export const [harnessInfo, setHarnessInfo] = createSignal<HarnessInstallInfo[]>([]);
export const [models, setModels] = createSignal<{ harnesses: HarnessModels[]; scoresError?: string } | null>(null);
export const [usage, setUsage] = createSignal<UsageSnapshot[]>([]);

export const messageOf = (e: unknown): string => (e instanceof Error ? e.message : String(e));

// ─── 앱 저장소 ───

let queue: Promise<unknown> = Promise.resolve();

/** 앱 설정 한 번의 읽기·바꾸기·쓰기. 앞 쓰기가 끝난 뒤에 읽으므로 두 바꿈이 서로를 지우지 않는다. */
export function updateApp(mutate: (s: AppSettings) => AppSettings): Promise<AppSettings> {
  const run = queue.then(async () => {
    // 옮기지 못한 깨진 파일 위에는 쓰지 않는다(백엔드도 거절하지만, 화면이 먼저 알게 한다).
    if (isStoreBlocked('app-settings')) throw new Error(t('settings.err.blocked'));
    const next = mutate(await readAppSettings());
    await writeAppSettings(next);
    setApp(next);
    return next;
  });
  queue = run.catch(() => undefined);
  return run;
}

export async function loadApp(): Promise<void> {
  setApp(await readAppSettings());
}

/** 고른 기기 탭. core의 설정 · 설치 · 모델표 · 사용량은 이 기기 것이다. */
export const [device, setDevice] = createSignal<Device>(LOCAL);

/** 고른 기기의 core에 묻는다. 답이 오기 전에 탭을 바꿨으면 그 답으로 화면을 고치지 않게 `null`이다. */
async function ask<M extends PublicMethod>(method: M, params: RequestParams<M>): Promise<RequestResult<M> | null> {
  const from = device();
  const r = await (from === LOCAL ? request(method, params) : request(method, params, from));
  return from === device() ? r : null;
}

// ─── core 설정 ───

/** 읽기마다 번호를 준다. 마지막 번호의 응답만 반영한다(화면을 닫고 다시 열면 앞 읽기의 늦은 응답은 버린다). */
let coreSeq = 0;
/** 읽기가 끝나기를 기다리는 편집. 성공이면 true, 실패면 false로 깨운다. */
let readyWaiters: ((ok: boolean) => void)[] = [];
/** 읽기를 기다리는 편집의 시한. 넘으면 그 편집은 저장하지 않고 실패로 알린다(큐가 영원히 멈추지 않게). */
const READY_WAIT_MS = 30_000;
const notRead = () => new Error(t('settings.core.notRead'));

function settleWaiters(ok: boolean): void {
  const waiting = readyWaiters;
  readyWaiters = [];
  for (const w of waiting) w(ok);
}

/** 앞 화면의 읽기가 아직 돌고 있을 수 있으니, 지금 읽기 번호를 올려 그 응답들을 버리게 한다. */
function invalidateCoreReads(): void {
  coreSeq += 1;
}

export async function loadCore(): Promise<void> {
  const seq = ++coreSeq;
  try {
    const r = await ask('settings.get', {});
    if (seq !== coreSeq || !r) return;
    setCoreValues(r.values);
    setCoreErrors(r.errors.map((x) => ({ ...x, message: renderText(language(), x.text) ?? x.message })));
    setCoreFailure(null);
    setCoreReady(true);
    settleWaiters(true);
  } catch (e) {
    if (seq !== coreSeq) return;
    setCoreFailure(messageOf(e));
    setCoreReady(false);
    settleWaiters(false);
  }
}

/** 값을 읽었으면 바로, 읽는 중이면 읽기가 끝날 때까지 기다린다. 읽기가 실패했으면 바로 거절한다. */
function untilCoreReady(): Promise<void> {
  const failure = coreFailure();
  if (failure) return Promise.reject(new Error(failure));
  if (coreReady()) return Promise.resolve();
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      readyWaiters = readyWaiters.filter((w) => w !== waiter);
      reject(notRead());
    }, READY_WAIT_MS);
    const waiter = (ok: boolean) => {
      clearTimeout(timer);
      if (ok) resolve();
      else reject(notRead());
    };
    readyWaiters.push(waiter);
  });
}

/**
 * 설정 파일에 쓴다. 틀린 값은 core가 거절하고, 성공하면 다시 읽어 화면이 파일과 같아지게 한다.
 * 다시 읽기가 실패하면 화면 값이 파일과 어긋나므로 실패로 알린다(다음 편집이 옛 값으로 시작하지 않게).
 */
export async function saveCore(patch: SettingsPatch): Promise<void> {
  await ask('settings.set', { patch });
  await loadCore();
  const failure = coreFailure();
  if (failure) throw new Error(failure);
}

let argQueue: Promise<unknown> = Promise.resolve();

/**
 * 하니스의 실행 인자를 한 번 바꾼다. 편집은 줄을 서서, 앞 편집이 저장돼 다시 읽힌 값에서 다음 편집을 계산한다.
 * 설정을 다시 여는 중이면 읽기가 끝날 때까지 기다린 뒤 실행한다(친 인자를 버리지 않는다). 읽기가 실패했으면 거절한다.
 */
export function editLaunchArgs(harness: Harness, change: (current: string[]) => string[]): Promise<void> {
  const key = `launchArgs.${harness}` as const;
  const from = device();
  const run = argQueue.then(async () => {
    await untilCoreReady();
    // 기다리는 사이 다른 기기의 탭으로 옮겼다. 그 기기의 설정에 쓰지 않는다.
    if (from !== device()) throw notRead();
    const values = coreValues();
    const current = values?.[key];
    if (!values || !Array.isArray(current)) throw notRead();
    const next = change(current);
    // 바뀐 게 없으면 쓰지 않는다(버린 빼기 등).
    if (next.length === current.length && next.every((x, i) => x === current[i])) return;
    await saveCore({ [key]: next } as SettingsPatch);
  });
  argQueue = run.catch(() => undefined);
  return run;
}

// ─── 설치 · 모델표 · 사용량 ───

export async function loadInstall(): Promise<void> {
  const [status, info] = await Promise.all([ask('install.status', {}), ask('install.harnesses', {})]);
  if (!status || !info) return;
  setInstall(status);
  setHarnessInfo(info.harnesses);
}

export async function repairHook(harness: HarnessInstallInfo['harness']): Promise<void> {
  await ask('install.repair', { harness });
  await loadInstall();
}

export async function loadModels(): Promise<void> {
  const r = await ask('models.table', { harnesses: [] });
  if (r) setModels({ harnesses: r.harnesses, scoresError: r.scoresError });
}

/** 한 하니스의 모델 등급을 고친다. 모델표 다시 읽기(하니스마다 모델 목록을 묻는다)는 몇 초 걸리므로 기다리지 않고,
 *  고친 등급을 바로 화면에 넣는다. 다른 하니스의 같은 모델 등급은 그대로다. */
export async function setTier(harness: Harness, id: string, tier: ModelTier): Promise<void> {
  const from = device();
  await ask('models.set', { id, tier, harness });
  const cur = models();
  if (from === device() && cur) {
    setModels({
      ...cur,
      harnesses: cur.harnesses.map((h) =>
        h.harness === harness ? { ...h, models: h.models.map((m) => (m.id === id ? { ...m, tier } : m)) } : h,
      ),
    });
  }
}

export async function loadUsage(): Promise<void> {
  const r = await ask('usage.get', {});
  if (r) setUsage(r.snapshots);
}

/** 기기 탭을 고를 때마다 부른다. 화면이 떠 있는 동안 core 이벤트와 연결 복구에 맞춰 자료를 다시 읽는다. 돌려받은 함수로 끈다. */
export function startSettingsData(): () => void {
  // 화면을 열 때마다 앞 화면의 core 값을 비우고, 다시 읽어 성공해야 편집을 연다.
  invalidateCoreReads();
  setCoreReady(false);
  setCoreValues(null);
  setCoreErrors([]);
  setCoreFailure(null);
  setInstall(null);
  setHarnessInfo([]);
  setModels(null);
  setUsage([]);
  const reload = () => {
    void loadApp();
    void loadCore();
    void loadInstall().catch(() => undefined);
    void loadModels().catch(() => undefined);
    void loadUsage().catch(() => undefined);
  };
  reload();
  const offs = [
    on('settings.changed', (_p, _epoch, from = LOCAL) => from === device() && void loadCore()),
    on('hooks.changed', (_p, _epoch, from = LOCAL) => from === device() && void loadInstall().catch(() => undefined)),
    on('usage.changed', (_p, _epoch, from = LOCAL) => from === device() && void loadUsage().catch(() => undefined)),
    onReady((r) => (r?.device ?? LOCAL) === device() && reload()),
  ];
  return () => {
    offs.forEach((off) => off());
    // 닫은 뒤에 늦게 온 읽기 응답은 화면 값으로 반영하지 않는다.
    invalidateCoreReads();
  };
}
