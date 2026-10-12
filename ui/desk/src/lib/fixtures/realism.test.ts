/**
 * 견본이 화면에 그럴듯한가(리드 46 2026-10-13: 후보 서랍 스크린샷의 '진입까지 +6860.78 %' — 같은 종목의 현재가 1,020 과 시나리오
 * 진입 71,000 이 다른 규모였다). 러너 골든(`rust/stock-host/tests/fixtures/runtime/golden`)의 모든 거리 블록에서 현재가와 진입·손절·
 * 목표의 차가 ±50 % 안이어야 한다 — 정민님이 보는 FIXTURE 화면이 말이 되는 값을 싣게. 계약 검사가 아니라 견본 품질 검사다.
 */
import { describe, expect, it } from 'vitest';

const goldens = import.meta.glob('../../../../../rust/stock-host/tests/fixtures/runtime/golden/*.json', { eager: true, import: 'default' });

/** 객체 트리에서 `distance_bp` 칸을 가진 것 전부 — [경로, bp]. */
function distances(value: unknown, path: string, out: [string, number][]): [string, number][] {
  if (Array.isArray(value)) value.forEach((v, i) => distances(v, `${path}[${i}]`, out));
  else if (value && typeof value === 'object') {
    for (const [k, v] of Object.entries(value)) {
      if (k === 'distance_bp' && typeof v === 'number') out.push([path, v]);
      else distances(v, `${path}.${k}`, out);
    }
  }
  return out;
}

describe('러너 골든 견본의 현실성', () => {
  it('골든을 읽었다', () => {
    expect(Object.keys(goldens).length).toBeGreaterThan(10);
  });

  it('현재가 ↔ 진입·손절·목표 거리는 ±50 % 안(±5000bp)', () => {
    const far = Object.entries(goldens).flatMap(([file, json]) =>
      distances(json, file.split('/').pop() ?? file, []).filter(([, bp]) => Math.abs(bp) > 5000),
    );
    expect(far).toEqual([]);
  });
});
