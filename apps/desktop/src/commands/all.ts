// 모듈마다의 commands.ts를 불러 등록하게 한다(계획 3.7절). 공통 틀이 뜰 때 부른다. 새 모듈은 commands.ts만 두면 모인다.
import.meta.glob('../**/commands.ts', { eager: true });
