// 고르기 칸이 쓰는 core 조회: 하니스별 모델표(models.table, `agent models`와 같은 조회)와 설치 상태(install.harnesses).
import { createSignal } from 'solid-js';
import type { Harness, HarnessInstallInfo, HarnessModels } from '@agentbridge/ui/protocol';
import { request } from '../../core/client';

export interface Catalog {
  models: Partial<Record<Harness, HarnessModels>>;
  install: Partial<Record<Harness, HarnessInstallInfo>>;
}

const [catalog, setCatalog] = createSignal<Catalog>({ models: {}, install: {} });
const [loading, setLoading] = createSignal(false);
/** 두 조회가 모두 실패했을 때의 사유. */
const [failure, setFailure] = createSignal<string | null>(null);
export { catalog, loading, failure };

let inflight: Promise<void> | null = null;
let installInflight: Promise<void> | null = null;

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** 모델표와 설치 상태를 새로 받는다. 받는 중이면 그 요청에 합친다. */
export function loadCatalog(): Promise<void> {
  inflight ??= (async () => {
    setLoading(true);
    const [models, install] = await Promise.allSettled([
      request('models.table', { harnesses: [] }),
      request('install.harnesses', {}),
    ]);
    setCatalog((cur) => ({
      models: models.status === 'fulfilled' ? Object.fromEntries(models.value.harnesses.map((h) => [h.harness, h])) : cur.models,
      install:
        install.status === 'fulfilled' ? Object.fromEntries(install.value.harnesses.map((h) => [h.harness, h])) : cur.install,
    }));
    setFailure(models.status === 'rejected' ? message(models.reason) : null);
    setLoading(false);
  })().finally(() => {
    inflight = null;
  });
  return inflight;
}

/** 설치 상태만 다시 받는다(앱을 연 채 하니스를 설치한 경우). 받는 중이면 그 요청에 합친다. 실패하면 받아 둔 값을 그대로 둔다. */
export function refreshInstall(): Promise<void> {
  installInflight ??= request('install.harnesses', {})
    .then((r) => {
      setCatalog((cur) => ({ ...cur, install: Object.fromEntries(r.harnesses.map((h) => [h.harness, h])) }));
    })
    .catch(() => undefined)
    .finally(() => {
      installInflight = null;
    });
  return installInflight;
}

/** 설치 상태를 받은 뒤 실행 파일을 못 찾은 하니스. 받기 전에는 막지 않는다. */
export function isMissing(h: Harness): boolean {
  const info = catalog().install[h];
  return info !== undefined && info.path === undefined;
}

/** 미설치로 막기 전에 설치 상태를 다시 조회해 본다. 그래도 못 찾았으면 true. */
export async function stillMissing(h: Harness): Promise<boolean> {
  if (!isMissing(h)) return false;
  await refreshInstall();
  return isMissing(h);
}
