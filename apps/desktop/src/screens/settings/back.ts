// '앱으로 돌아가기'. 전체 화면이 들어가기 전에 보던 화면으로 돌아간다(state의 returnCenter를 store.closeScreen()이 쓴다).
import { closeScreen } from '../../state/store';

export function goBack(): void {
  closeScreen();
}
