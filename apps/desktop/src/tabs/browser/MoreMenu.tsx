import { Show } from 'solid-js';
import { openMenu, type MenuItem } from '../../overlays';
import { t } from '../../i18n';
import { Icon } from '../../ui/icons';
import { setViewport, viewportOf, VIEWPORT_PRESETS, type Viewport } from './viewport';

const same = (a: Viewport, b: Viewport) => a.kind === b.kind && (a.kind === 'responsive' || (b.kind === 'size' && a.width === b.width && a.height === b.height && a.mobile === b.mobile));

export function MoreMenu(props: { tabId: string }) {
  const current = () => viewportOf(props.tabId);
  const sizeLabel = () => {
    const v = current();
    return v.kind === 'size' ? `${v.width} × ${v.height}` : '';
  };
  const open = async (anchor: HTMLElement) => {
    const v = current();
    const choices: MenuItem[] = VIEWPORT_PRESETS.map(({ id, viewport }) => ({
      id,
      label: t(`browser.viewport.${id}`),
      checked: same(v, viewport),
    }));
    if (v.kind === 'size' && !VIEWPORT_PRESETS.some(({ viewport }) => same(v, viewport))) {
      choices.push({ id: 'custom', label: `${v.width} × ${v.height}`, checked: true });
    }
    const picked = await openMenu(anchor.getBoundingClientRect(), [{ header: t('browser.viewport') }, ...choices], { align: 'right', minWidth: 224, probe: 'browser.viewport' });
    const item = VIEWPORT_PRESETS.find((x) => x.id === picked);
    if (item) void setViewport(props.tabId, item.viewport).catch(() => undefined);
  };
  return (
    <>
      <Show when={current().kind === 'size'}>
        <button type="button" class="vpz" title={t('browser.viewport')} onClick={(e) => void open(e.currentTarget)}>
          {sizeLabel()}
        </button>
      </Show>
      <button type="button" class="ib vp-more" aria-label={t('browser.more')} title={t('browser.more')} onClick={(e) => void open(e.currentTarget)}>
        <Icon name="more" size={16} />
      </button>
    </>
  );
}
