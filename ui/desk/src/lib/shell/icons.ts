/** 레일·폰 탭 바·더보기 아이콘(24 상자, 1.7 선 — TERDIEN 시안 레일과 같은 모양). 장식이 아니라 페이지 식별용이며 글자 라벨과 함께 쓴다. */
import type { PageId } from '../nav';

export const PAGE_ICON: Record<PageId | 'more', string> = {
  // 브리핑: 접힌 문서
  brief: 'M5 4h11l3 3v13H5zM8 9h8M8 13h8M8 17h5',
  // 자동매매: 맥박선
  auto: 'M3 12h4l3-7 4 14 3-7h4',
  // 종목: 캔들
  stock: 'M7 4v16M17 4v16M5 8h4v7H5zM15 6h4v6h-4z',
  // 시스템: 서버 두 칸
  system: 'M4 4h16v6H4zM4 14h16v6H4zM8 7h.01M8 17h.01',
  // 자료실: 펼친 책
  library: 'M4 5h6a2 2 0 012 2v12a2 2 0 00-2-2H4zM20 5h-6a2 2 0 00-2 2v12a2 2 0 012-2h6z',
  // 더보기: 점 셋
  more: 'M6 12h.01M12 12h.01M18 12h.01',
};
