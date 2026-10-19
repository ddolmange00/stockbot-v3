/** 레일·폰 탭 바·더보기 아이콘(24 상자, 1.7 선 — TERDIEN 시안 레일과 같은 모양). 장식이 아니라 페이지 식별용이며 글자 라벨과 함께 쓴다. */
import type { PageId } from '../nav';

export const PAGE_ICON: Record<PageId | 'more', string> = {
  // 브리핑: 접힌 문서
  brief: 'M5 4h11l3 3v13H5zM8 9h8M8 13h8M8 17h5',
  // 자동매매: 맥박선
  auto: 'M3 12h4l3-7 4 14 3-7h4',
  // 시장 후보: 거름망
  discover: 'M4 6h16M7 12h10M10 18h4',
  // 종목분석: 캔들
  analysis: 'M7 4v16M17 4v16M5 8h4v7H5zM15 6h4v6h-4z',
  // 계좌: 지갑
  account: 'M3 7h18v12H3zM3 7l3-3h12l3 3M16 13h2',
  // 시스템: 서버 두 칸
  system: 'M4 4h16v6H4zM4 14h16v6H4zM8 7h.01M8 17h.01',
  // 지도·자료실: 접힌 지도
  atlas: 'M3 6l6-2 6 2 6-2v14l-6 2-6-2-6 2zM9 4v14M15 6v14',
  // 더보기: 점 셋
  more: 'M6 12h.01M12 12h.01M18 12h.01',
};
