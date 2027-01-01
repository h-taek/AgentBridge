import { render } from 'solid-js/web';
import './theme/theme.css';
import { Shell } from './shell';

document.documentElement.dataset.os = hostOs;
render(() => <Shell />, document.getElementById('root')!);
import { hostOs } from '@ergane/ui/platform';
