import type { Tab } from '../../state/model';

export function PlaceholderBody(props: { tab: Tab; visible: boolean; focused: boolean }) {
  return (
    <div class="vbody" data-visible={props.visible} data-focused={props.focused}>
      {props.tab.title}
    </div>
  );
}
