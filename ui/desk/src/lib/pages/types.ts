/**
 * 서브탭 자리표시 명세 — plan/UI.md §5 와이어프레임 표를 그대로 옮긴 글(값·수치 없음).
 * 09-23 실측 건수 같은 시점 값은 옮기지 않는다(자리표시가 현재 데이터처럼 읽히지 않게).
 */

export type ZoneKind = '실시간' | '차트' | '표' | '요약' | '부가';

export interface ZoneSpec {
  /** 명세의 칸 id(A·Z1·P3…). 명세에 id 가 없는 영역은 비운다. */
  id?: string;
  name: string;
  /** 데스크톱 12열 폭 — 명세에 적힌 경우만. */
  width?: number;
  kind?: ZoneKind;
  content: string;
  /** 데이터(현재 → 목표 조회 모델) */
  data?: string;
  /** 클릭·팝업 */
  popup?: string;
}

export interface SubtabSpec {
  /** 명세에 서브탭 고유 질문이 있을 때만. 없으면 화면은 페이지 질문(§3)을 그 표시와 함께 쓴다. */
  question?: string;
  /** 이 서브탭이 담는 것(명세 문구). */
  summary?: string;
  /** §13 구현 단계 */
  stage: number;
  /** 모든 서브탭 위에 고정되는 머리(종목분석 H). */
  header?: ZoneSpec;
  zones: ZoneSpec[];
  /** 이 서브탭이 초점을 두는 영역 id(같은 배치를 나눠 쓰는 계좌 페이지). */
  focus?: string[];
  notes?: string[];
  /** §8 패리티 판정(09-23 실측) — 미지원 칩으로 그린다. */
  unsupported?: { market: string; reason: string }[];
  /** 명세상 생산자가 아직 없는 칸. */
  gaps?: { field: string; reason: string }[];
}

export type PageSpec = Record<string, SubtabSpec>;
