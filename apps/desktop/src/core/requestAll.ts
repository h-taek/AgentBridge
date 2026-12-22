import type { RequestParams, RequestResult } from '@agentbridge/ui/protocol';
import { request, type PublicMethod } from './client';
import { onlineHosts } from './devices';

/** 이 기기와 붙은 원격 기기 전부에 묻고 붙인 순서로 돌려준다. 원격 하나가 답하지 못하면 그 기기 것만 뺀다. 이 기기의 실패는 그대로 실패다. */
export async function requestAll<M extends PublicMethod>(method: M, params: RequestParams<M>): Promise<RequestResult<M>[]> {
  const remote = onlineHosts().map((d) => request(method, params, d).catch(() => null));
  const first = await request(method, params);
  return [first, ...(await Promise.all(remote)).filter((r) => r !== null)];
}
