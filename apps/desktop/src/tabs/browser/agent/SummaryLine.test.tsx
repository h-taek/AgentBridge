import { render } from 'solid-js/web';
import { expect, it, vi } from 'vitest';

vi.mock('../../../state/store', () => ({ state: { sessions: { '/ws': [{ sessionId: 's', model: 'claude', title: '리팩터' }] } } }));
import { grant } from './owners';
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
    expect(band?.textContent).toBe('항목을 연다');
    setSummary('summary-test-tab', 's', undefined);
    expect(host.querySelector('.agent-summary-band')).toBe(band);
    expect(band?.textContent).toContain('리팩터');
  } finally { dispose(); }
});
