import { render } from 'solid-js/web';
import { expect, it, vi } from 'vitest';

vi.mock('../../../state/store', () => ({ state: { sessions: { '/ws': [{ sessionId: 's', model: 'claude', title: '리팩터', running: true }] } } }));
import { grant, ownerOf } from './owners';
import { setSummary } from './summary';
import { Summary } from './SummaryLine';

it('에이전트 탭이 되면 띠가 생기고, 설명이 없으면 조작 중 문구를, 있으면 설명을 같은 띠에 보인다', () => {
  const host = document.createElement('div');
  const dispose = render(() => <Summary tabId="summary-test-tab" />, host);
  try {
    expect(host.querySelector('.agent-summary-band')).toBeNull();
    grant('summary-test-tab', { sessionId: 's' });
    const band = host.querySelector('.agent-summary-band');
    expect(band).not.toBeNull();
    expect(band?.textContent).toContain('리팩터');
    setSummary('summary-test-tab', 's', '항목을 연다');
    expect(host.querySelector('.agent-summary-band')).toBe(band);
    expect(band?.querySelector('.agent-summary-text')?.textContent).toBe('항목을 연다');
    setSummary('summary-test-tab', 's', undefined);
    expect(host.querySelector('.agent-summary-band')).toBe(band);
    expect(band?.textContent).toContain('리팩터');
  } finally { dispose(); }
});

// 잡는 결함: '조작 끊기'를 눌러도 탭이 세션에 남아 띠가 그대로이고 에이전트가 계속 조작한다(spec/02 6.10절).
it('조작 끊기를 누르면 그 탭이 세션에서 떨어지고 띠가 걷힌다', () => {
  const host = document.createElement('div');
  document.body.append(host); // 클릭은 문서에 단 위임 처리기가 받는다
  const dispose = render(() => <Summary tabId="summary-cut-tab" />, host);
  try {
    grant('summary-cut-tab', { sessionId: 's' });
    host.querySelector<HTMLElement>('[data-probe="browser.agent.cut"]')!.click();
    expect(ownerOf('summary-cut-tab')).toBeUndefined();
    expect(host.querySelector('.agent-summary-band')).toBeNull();
  } finally { dispose(); host.remove(); }
});
