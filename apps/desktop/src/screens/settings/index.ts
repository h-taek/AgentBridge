// 설정 화면 등록(계획 3.5절). 등록부가 이 모듈을 뜰 때 불러오므로, 창의 모양 설정도 여기서 한 번 맞춘다.
import { defineScreen } from '../registry';
import { bootAppearance } from './appearance';
import { bootDiagnostics } from './diagnostics';
import { Settings } from './Settings';
import { bootUpdates } from './updates';
import './settings.css';

bootAppearance();
bootDiagnostics();
bootUpdates();

export default defineScreen({ id: 'settings', Body: Settings });
