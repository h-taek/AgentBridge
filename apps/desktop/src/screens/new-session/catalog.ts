// 고르기 칸이 쓰는 core 조회: 하니스별 모델표(models.table, `agent models`와 같은 조회)와 설치 상태(install.harnesses). 기기마다 한 벌이다.
import { createSignal } from 'solid-js';
import type { Harness, HarnessInstallInfo, HarnessModels } from '@agentbridge/ui/protocol';
import { request } from '../../core/client';
import { LOCAL, type Device } from '../../core/ref';

export interface Catalog {
  models: Partial<Record<Harness, HarnessModels>>;
  install: Partial<Record<Harness, HarnessInstallInfo>>;
  loading: boolean;
  /** 모델표 조회가 실패했을 때의 사유. */
  failure: string | null;
}

const EMPTY: Catalog = { models: {}, install: {}, loading: false, failure: null };
const [catalogs, setCatalogs] = createSignal<Record<Device, Catalog>>({});
const change = (device: Device, patch: (cur: Catalog) => Partial<Catalog>): void => {
  setCatalogs((all) => {
    const cur = all[device] ?? EMPTY;
    return { ...all, [device]: { ...cur, ...patch(cur) } };
  });
};

export const catalog = (device: Device = LOCAL): Catalog => catalogs()[device] ?? EMPTY;

const inflight = new Map<Device, Promise<void>>();
const installInflight = new Map<Device, Promise<void>>();

/** 도는 조회가 있으면 그것에 합친다. */
function once(table: Map<Device, Promise<void>>, device: Device, run: () => Promise<void>): Promise<void> {
  const cur = table.get(device);
  if (cur) return cur;
  const p = run().finally(() => table.delete(device));
  table.set(device, p);
  return p;
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** 모델표와 설치 상태를 새로 받는다. */
export const loadCatalog = (device: Device = LOCAL): Promise<void> =>
  once(inflight, device, async () => {
    change(device, () => ({ loading: true }));
    const [models, install] = await Promise.allSettled([
      request('models.table', { harnesses: [] }, device),
      request('install.harnesses', {}, device),
    ]);
    change(device, (cur) => ({
      models: models.status === 'fulfilled' ? Object.fromEntries(models.value.harnesses.map((h) => [h.harness, h])) : cur.models,
      install:
        install.status === 'fulfilled' ? Object.fromEntries(install.value.harnesses.map((h) => [h.harness, h])) : cur.install,
      failure: models.status === 'rejected' ? message(models.reason) : null,
      loading: false,
    }));
  });

/** 설치 상태만 다시 받는다(앱을 연 채 하니스를 설치한 경우). 실패하면 받아 둔 값을 그대로 둔다. */
export const refreshInstall = (device: Device = LOCAL): Promise<void> =>
  once(installInflight, device, () =>
    request('install.harnesses', {}, device).then(
      (r) => change(device, () => ({ install: Object.fromEntries(r.harnesses.map((h) => [h.harness, h])) })),
      () => undefined,
    ),
  );

/** 설치 상태를 받은 뒤 실행 파일을 못 찾은 하니스. 받기 전에는 막지 않는다. */
export function isMissing(h: Harness, device: Device = LOCAL): boolean {
  const info = catalog(device).install[h];
  return info !== undefined && info.path === undefined;
}

/** 미설치로 막기 전에 설치 상태를 다시 조회해 본다. 그래도 못 찾았으면 true. */
export async function stillMissing(h: Harness, device: Device = LOCAL): Promise<boolean> {
  if (!isMissing(h, device)) return false;
  await refreshInstall(device);
  return isMissing(h, device);
}
