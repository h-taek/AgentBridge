import { Show } from 'solid-js';
import { openMenu, type MenuItem } from '../../overlays';
import { t } from '../../i18n';
import { Icon } from '../../ui/icons';
import { presetViewport, setViewport, viewportOf, VIEWPORT_GROUPS } from './viewport';

const px = (width: number, height: number) => `${width} × ${height}`;

export function MoreMenu(props: { tabId: string }) {
  const current = () => viewportOf(props.tabId);
  const sizeLabel = () => {
    const v = current();
    return v.kind === 'size' ? px(v.width, v.height) : '';
  };
  const open = async (anchor: HTMLElement) => {
    const v = current();
    const isCurrent = ([w, h]: [number, number]) => v.kind === 'size' && v.width === w && v.height === h;
    const choices: MenuItem[] = [
      { id: 'responsive', label: t('browser.viewport.responsive'), checked: v.kind === 'responsive' },
      ...VIEWPORT_GROUPS.map(({ id, sizes }) => ({
        id,
        label: id.includes(':') ? id : t(`browser.viewport.${id}`),
        checked: sizes.some(isCurrent),
        children: sizes.map((size) => ({ id: size.join('x'), label: px(...size), checked: isCurrent(size) })),
      })),
    ];
    if (v.kind === 'size' && !VIEWPORT_GROUPS.some(({ sizes }) => sizes.some(isCurrent))) {
      choices.push({ id: 'custom', label: px(v.width, v.height), checked: true });
    }
    const picked = await openMenu(anchor.getBoundingClientRect(), [{ header: t('browser.viewport') }, ...choices], { align: 'right', minWidth: 224, probe: 'browser.viewport' });
    if (!picked || picked === 'custom') return;
    const next = picked === 'responsive' ? ({ kind: 'responsive' } as const) : presetViewport(...(picked.split('x').map(Number) as [number, number]));
    void setViewport(props.tabId, next).catch(() => undefined);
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
