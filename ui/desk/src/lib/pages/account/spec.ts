/**
 * plan/UI.md §5.5 계좌 — "브로커에 실제로 무엇이 있나 (가상 장부와 분리)"
 * 명세는 계좌 페이지에 배치 하나(AC1–AC5)를 둔다. 세 서브탭은 같은 배치를 보여 주고 자기 칸에 초점을 둔다.
 */
import type { PageSpec, ZoneSpec } from '../types';

const ZONES: ZoneSpec[] = [
  {
    id: 'AC1',
    name: '계좌 판독줄',
    width: 12,
    kind: '실시간',
    content: '평가 · 예수금 · 오늘/이번 주/이번 달/올해 실현 · USD/KRW · 동기화 시각',
    data: 'positions lanes MANUAL_EXTERNAL · performance · /api/capital → ui.account.v1',
  },
  {
    id: 'AC2',
    name: '보유·현금',
    width: 8,
    kind: '표',
    content: '종목 · 수량 · 평단 · 현재가 · 평가손익 · 비중. 시세는 보이는 종목만 구독(현재의 5초 전체 폴링 폐지)',
    data: 'ui.account.v1',
    popup: '행 → P-01 · [보유 맞추기](Toss 새로고침)는 P-11 계약 뒤',
  },
  {
    id: 'AC3',
    name: '성장 곡선',
    width: 4,
    kind: '차트',
    content: '입금 보정 NAV',
    data: 'performance 곡선 → ui.account.v1',
    popup: '기간 선택',
  },
  {
    id: 'AC4',
    name: '체결',
    width: 7,
    kind: '표',
    content: '최근 체결 기록',
    data: 'performance 체결 기록 → ui.account.v1',
    popup: '기간 선택',
  },
  {
    id: 'AC5',
    name: '계획 준수',
    width: 5,
    kind: '부가',
    content: '보유 계획 대비 이탈·AI 조언(보유자용). "손절·목표 직접 지정"은 명령 계약 뒤',
    data: '/api/position/manual/review · /api/position/manual/advice(쓰기 — 계약 뒤)',
  },
];

const NOTES = ['Toss 읽기 전용 실계좌. 자동매매의 가상 장부와 숫자를 섞지 않는다. 상단 토글 [국장 · 미장 · 합산(환산 명시)]'];

export const ACCOUNT: PageSpec = {
  holdings: { summary: '보유·현금 — AC1·AC2·AC3', stage: 6, zones: ZONES, focus: ['AC1', 'AC2', 'AC3'], notes: NOTES },
  fills: { summary: '체결 — AC4', stage: 6, zones: ZONES, focus: ['AC4'], notes: NOTES },
  plan: { summary: '계획 준수 — AC5', stage: 6, zones: ZONES, focus: ['AC5'], notes: NOTES },
};
