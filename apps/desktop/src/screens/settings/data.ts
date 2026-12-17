// 설정 화면의 자료 층. 앱 저장소(화면 설정)와 core(core 동작 설정·설치·모델표·사용량)를 읽고 쓴다.
// 쓰기는 앱 저장소만 직렬화한다(같은 파일을 두 번 읽고 쓰면 한쪽 값이 사라지므로). core 쓰기는 core가 순서를 정한다.
import { createSignal } from 'solid-js';
import type {
  Harness,
  HarnessInstallInfo,
  HarnessModels,
  InstallStatusResult,
  ModelTier,
  SettingsError,
  SettingsPatch,
  SettingsValues,
  UsageSnapshot,
} from '@agentbridge/ui/protocol';
import { isStoreBlocked, readAppSettings, writeAppSettings } from '../../app_store/api';
import { DEFAULT_APP_SETTINGS, type AppSettings } from '../../app_store/files';
import { on, onReady, request } from '../../core/client';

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
    if (isStoreBlocked('app-settings')) throw new Error('깨진 앱 설정 파일을 옮기지 못해 바꿀 수 없다. 파일을 고친 뒤 다시 연다');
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

// ─── core 설정 ───

export async function loadCore(): Promise<void> {
  try {
    const r = await request('settings.get', {});
    setCoreValues(r.values);
    setCoreErrors(r.errors);
    setCoreFailure(null);
    setCoreReady(true);
  } catch (e) {
    setCoreFailure(messageOf(e));
    setCoreReady(false);
  }
}

/**
 * 설정 파일에 쓴다. 틀린 값은 core가 거절하고, 성공하면 다시 읽어 화면이 파일과 같아지게 한다.
 * 다시 읽기가 실패하면 화면 값이 파일과 어긋나므로 실패로 알린다(다음 편집이 옛 값으로 시작하지 않게).
 */
export async function saveCore(patch: SettingsPatch): Promise<void> {
  await request('settings.set', { patch });
  await loadCore();
  const failure = coreFailure();
  if (failure) throw new Error(failure);
}

let argQueue: Promise<unknown> = Promise.resolve();

/**
 * 하니스의 실행 인자를 한 번 바꾼다. 편집은 줄을 서서, 앞 편집이 저장돼 다시 읽힌 값에서 다음 편집을 계산한다.
 * core 설정을 아직 못 읽었거나 읽기가 실패했으면 거절한다(없는 값을 빈 배열로 보고 덮어쓰지 않는다).
 */
export function editLaunchArgs(harness: Harness, change: (current: string[]) => string[]): Promise<void> {
  const key = `launchArgs.${harness}` as const;
  const run = argQueue.then(async () => {
    const values = coreValues();
    const current = values?.[key];
    if (!coreReady() || !values || coreFailure() || !Array.isArray(current)) throw new Error('core 설정을 아직 읽지 못했다');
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
  const [status, info] = await Promise.all([request('install.status', {}), request('install.harnesses', {})]);
  setInstall(status);
  setHarnessInfo(info.harnesses);
}

export async function repairHook(harness: HarnessInstallInfo['harness']): Promise<void> {
  await request('install.repair', { harness });
  await loadInstall();
}

export async function loadModels(): Promise<void> {
  const r = await request('models.table', { harnesses: [] });
  setModels({ harnesses: r.harnesses, scoresError: r.scoresError });
}

export async function setTier(id: string, tier: ModelTier): Promise<void> {
  await request('models.set', { id, tier });
  await loadModels();
}

export async function loadUsage(): Promise<void> {
  setUsage((await request('usage.get', {})).snapshots);
}

/** 화면이 떠 있는 동안 core 이벤트와 연결 복구에 맞춰 자료를 다시 읽는다. 돌려받은 함수로 끈다. */
export function startSettingsData(): () => void {
  // 화면을 열 때마다 앞 화면의 core 값을 비우고, 다시 읽어 성공해야 편집을 연다.
  setCoreReady(false);
  setCoreValues(null);
  setCoreErrors([]);
  setCoreFailure(null);
  const reload = () => {
    void loadApp();
    void loadCore();
    void loadInstall().catch(() => undefined);
    void loadModels().catch(() => undefined);
    void loadUsage().catch(() => undefined);
  };
  reload();
  const offs = [
    on('settings.changed', () => void loadCore()),
    on('hooks.changed', () => void loadInstall().catch(() => undefined)),
    on('usage.changed', () => void loadUsage().catch(() => undefined)),
    onReady(reload),
  ];
  return () => offs.forEach((off) => off());
}
