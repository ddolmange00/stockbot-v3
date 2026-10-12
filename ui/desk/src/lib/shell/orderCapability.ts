/**
 * 주문 능력 표기(검수 G-15) — 안전 모델의 `order_capability`·`env` 는 아직 구 Python 수집 작업의 설정값(legacy export `system`)이다.
 * 모드가 러너 heartbeat(`mode_source = RUST_RUNTIME`)이면 두 원천이 다르므로 한 배지에 합치지 않는다(`badge = null`) — 툴팁·운용
 * 상태에는 출처를 붙여 남긴다. 옛 배포(모드도 legacy)는 이전처럼 배지 꼬리에 붙인다. 러너·execd 의 주문 능력은 백엔드 계약 공백이다.
 */
import type { SafetyData } from '../data/contracts';
import { say } from '../glossary';

export function orderCapabilityNote(d: Pick<SafetyData, 'mode_source' | 'order_capability'>): { badge: string | null; source: string } {
  if (d.mode_source === 'RUST_RUNTIME') return { badge: null, source: '구 수집 작업 설정값 — 러너·execd 기록 아님(백엔드 계약 공백)' };
  return { badge: d.order_capability === 'DISABLED' ? '주문 없음' : say('capability', d.order_capability, '주문 능력 값 없음'), source: '구 export 설정값' };
}
