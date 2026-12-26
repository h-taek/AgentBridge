import { on, request } from '../../../core/client';
import { rawMessage } from '../../../invoke';
import { execute } from './command';
import { loadOwners } from './ownersStore';

/** CLI 결과에는 빈 출력이 아니면 마지막 줄바꿈이 하나 이상 있어야 한다. */
function endLine(s: string): string { return s && !s.endsWith('\n') ? `${s}\n` : s; }

let started = false;
export function startBrowserAgentEvents(): void {
  if (started) return;
  started = true;
  on('browser.command', (p, _epoch, device) => {
    void (async () => {
      let result: Awaited<ReturnType<typeof execute>>;
      try { await loadOwners(); result = await execute(p); }
      catch (error: unknown) {
        result = { exitCode: 1, stdout: '', stderr: `ergane: ${rawMessage(error)}` };
      }
      await request('browser.result', { requestId: p.requestId, ...result, stdout: endLine(result.stdout), stderr: endLine(result.stderr) }, device);
    })().catch(() => undefined);
  });
}
