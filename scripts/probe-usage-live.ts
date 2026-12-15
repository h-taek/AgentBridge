// 실측 프로브 — 실제 자격증명으로 세 엔드포인트를 한 번씩 친다.
// 토큰은 찍지 않는다. 상태와 창 값만 낸다.
// 실행: apps/extension에서 NODE_PATH와 ts-node/register를 지정한다.
// TS_NODE_TRANSPILE_ONLY=true NODE_PATH="$PWD/node_modules" node -r ts-node/register ../../scripts/probe-usage-live.ts
import { CLI_KINDS } from '@agentbridge/core';
import { systemCredentialIO } from '../apps/extension/src/core/usage/credentials';
import { fetchUsage, systemFetch } from '../apps/extension/src/core/usage/fetchUsage';

async function main(): Promise<void> {
  for (const cli of CLI_KINDS) {
    const started = Date.now();
    const snapshot = await fetchUsage(cli, {
      io: systemCredentialIO(),
      fetchFn: systemFetch,
      // 프로브는 CLI를 띄우지 않는다. 401이 나면 그대로 unauthenticated로 본다.
      refresh: async () => {},
      now: () => Date.now(),
    });
    const ms = Date.now() - started;
    if (snapshot === null) {
      console.log(`${cli.padEnd(7)} 자격증명 없음 (${ms}ms)`);
      continue;
    }
    const windows = snapshot.windows
      .map((w) => `${w.id}=${w.usedPercent}% 사용 (잔량 ${(100 - w.usedPercent).toFixed(1)}%)`)
      .join(' · ');
    console.log(
      `${cli.padEnd(7)} ${snapshot.status.padEnd(15)} plan=${snapshot.planName ?? '-'} ${windows} (${ms}ms)`,
    );
  }
}

void main();
