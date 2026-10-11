/**
 * 판단 권한 0 코드 — 러너(자동매매)가 진입·사이징·청산에 읽지 않는 블록이라고 생산자·표면이 밝힌 값
 * (desk ↔ runner parity 2, `docs/research/2026-10-11-desk-runner-parity.md` B). 블록마다 실리는 칸 이름이 다르다:
 * `authority`(점수·슬리브·관측 태그·선정 품질·설명 블록) · `role`(차트 존·패턴·구조·엣지) · `use`(회전 지도).
 *
 * 관측 표지(`ObserveMark`)는 이 목록의 코드일 때만 그린다 — 코드가 없거나 모르는 코드, `SHADOW_DECISION`(러너 판단),
 * `PIT`(스캔 입력 자격), `READ_ONLY`(계좌 접근) 는 표지가 없다. 화면이 '러너 미사용'을 지어내지 않는다.
 */
export const OBSERVE_CODES: ReadonlySet<string> = new Set([
  'OBSERVE_ONLY',
  'CONTEXT_ONLY',
  'EXPLANATION_ONLY',
  'WATCH_ONLY',
  'DISPLAY_ONLY',
  'RESEARCH_ONLY_NOT_EXECUTION',
  'RESEARCH_ONLY_THEORY_PRIOR_NOT_EXECUTION',
  'OBSERVATION_WEIGHT_0',
  'OBSERVATION_ONLY_NOT_SELECTION_OR_ENTRY',
]);

/** 관측 표지를 칸 안에 점으로만 둘 때(`ObserveMark passive`) 그 칸의 접근 이름에 덧붙이는 말. */
export const OBSERVE_SR = '관측 — 러너(자동매매)는 진입·사이징·청산에 쓰지 않음';

/** 판단 권한 0 코드인가. */
export const observeOnly = (code: string | null | undefined): code is string => typeof code === 'string' && OBSERVE_CODES.has(code);

/**
 * 행마다 권한 코드가 실리는 블록(슬리브 신호 등)의 표지 코드 — 모든 행이 판단 권한 0 이면 첫 행의 코드, 하나라도 아니면(또는 행이 없으면)
 * null. 블록 머리에 표지 하나만 붙인다(행마다 붙이지 않는다 — §4.6).
 */
export function commonObserve(codes: readonly (string | null | undefined)[]): string | null {
  if (!codes.length || !codes.every(observeOnly)) return null;
  return codes[0] ?? null;
}
