import { on, request } from '../../../core/client';
import { execute } from './command';

let started = false;
export function startBrowserAgentEvents(): void {
  if (started) return;
  started = true;
  on('browser.command', (p) => {
    void execute(p).then((result) => request('browser.result', { requestId: p.requestId, ...result })).catch((error: unknown) => {
      void request('browser.result', { requestId: p.requestId, exitCode: 1, stdout: '', stderr: `agentbridge: ${error instanceof Error ? error.message : String(error)}` });
    });
  });
}
