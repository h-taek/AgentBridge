import { render } from 'solid-js/web';
import { expect, it, vi } from 'vitest';

vi.mock('../../../state/store', () => ({ state: { sessions: { '/ws': [{ sessionId: 's', model: 'claude' }] } } }));
import { grant } from './owners';
import { setSummary } from './summary';
import { Summary } from './SummaryLine';

it('에이전트 탭이 되면 빈 띠가 생기고 설명 변경에도 같은 띠를 유지한다', () => {
  const host = document.createElement('div');
  const dispose = render(() => <Summary tabId="summary-test-tab" />, host);
  try {
    expect(host.querySelector('.agent-summary-band')).toBeNull();
    grant('summary-test-tab', { sessionId: 's' });
    const band = host.querySelector('.agent-summary-band');
    expect(band).not.toBeNull();
    expect(band?.querySelector('.agent-summary-dot')).toBeNull();
    setSummary('summary-test-tab', 's', '항목을 연다');
    expect(host.querySelector('.agent-summary-band')).toBe(band);
    expect(band?.textContent).toBe('항목을 연다');
    expect(band?.querySelector('.agent-summary-dot')).not.toBeNull();
    setSummary('summary-test-tab', 's', undefined);
    expect(host.querySelector('.agent-summary-band')).toBe(band);
    expect(band?.textContent).toBe('');
    expect(band?.querySelector('.agent-summary-dot')).toBeNull();
  } finally { dispose(); }
});
