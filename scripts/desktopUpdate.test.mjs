import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import { latestJson } from './desktopUpdate.mjs';

describe('desktop latest.json', () => {
  // 잡는 결함: 칸 이름 · 플랫폼 키 · 묶음 주소가 틀려, 설치된 앱이 업데이트를 못 찾거나 받지 못한다(실패는 조용하다).
  // 기대값: Tauri v2 updater 정적 JSON 형식, spec/03 14절의 릴리스 태그 desktop-v<버전>과 발행물 이름.
  it('points the darwin-aarch64 entry at the app archive of that version release with its signature', () => {
    assert.deepEqual(latestJson({ version: '0.14.0', signature: 'c2ln', pubDate: '2026-12-22T00:00:00.000Z' }), {
      version: '0.14.0',
      pub_date: '2026-12-22T00:00:00.000Z',
      platforms: {
        'darwin-aarch64': {
          signature: 'c2ln',
          url: 'https://github.com/h-taek/AgentBridge/releases/download/desktop-v0.14.0/agentbridge-desktop-darwin-arm64-0.14.0.app.tar.gz',
        },
      },
    });
  });
});
