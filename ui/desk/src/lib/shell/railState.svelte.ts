/**
 * 왼쪽 레일 접힘 상태 — plan/UI.md §4.4. 접기·펼치기 단추는 상단 바 마크 오른쪽 아이콘 하나(2026-09-27 대표님 — 레일 아래
 * "접기" 글자 줄 없음), 레일은 이 값을 읽기만 한다. 저장값이 없으면 1100px 이하에서 접힌 채 시작한다.
 */
import { readString, writeString } from '../storage';

class RailState {
  collapsed = $state(false);

  constructor() {
    const stored = readString('railCollapsed');
    this.collapsed = stored === null ? window.matchMedia('(max-width: 1100px)').matches : stored === '1';
  }

  toggle(): void {
    this.collapsed = !this.collapsed;
    writeString('railCollapsed', this.collapsed ? '1' : '0');
  }
}

export const rail = new RailState();
