import { describe, expect, it } from 'vitest';
import { firstShown, groupInOrder, groupRunsBy, moreLabel, nextShown } from './phoneList';

describe('폰 목록 묶음 · 앞 몇 줄(10-27 폰 문법)', () => {
  it('정해진 순서의 묶음, 빈 묶음은 빼고 묶음 안은 입력 순서 그대로', () => {
    const items = [
      { n: 'a', g: 'WATCH' },
      { n: 'b', g: 'CANDIDATE' },
      { n: 'c', g: 'WATCH' },
      { n: 'd', g: 'CANDIDATE' },
    ];
    const out = groupInOrder(items, (x) => x.g, ['HELD', 'CANDIDATE', 'WATCH']);
    expect(out.map((g) => g.key)).toEqual(['CANDIDATE', 'WATCH']);
    expect(out[0].items.map((x) => x.n)).toEqual(['b', 'd']);
    expect(out[1].items.map((x) => x.n)).toEqual(['a', 'c']);
  });

  it('순서표에 없는 열쇠는 뒤에 처음 나온 순서로(항목을 버리지 않음)', () => {
    const out = groupInOrder([{ g: 'X' }, { g: 'A' }, { g: 'Y' }, { g: 'X' }], (x) => x.g, ['A']);
    expect(out.map((g) => [g.key, g.items.length])).toEqual([
      ['A', 1],
      ['X', 2],
      ['Y', 1],
    ]);
  });

  it('이어지는 같은 열쇠끼리 한 묶음 — 떨어져 다시 나오면 새 묶음', () => {
    const out = groupRunsBy(['10-23', '10-23', '10-21', '10-23'], (d) => d);
    expect(out.map((g) => [g.key, g.items.length])).toEqual([
      ['10-23', 2],
      ['10-21', 1],
      ['10-23', 1],
    ]);
  });

  it('처음 줄 수 — 두 줄 이하만 남으면 전부(“1종목 남음” 단추를 두지 않음)', () => {
    expect(firstShown(6, 5)).toBe(6);
    expect(firstShown(7, 5)).toBe(7);
    expect(firstShown(8, 5)).toBe(5);
    expect(firstShown(3, 5)).toBe(3);
  });

  it('[더 보기] — 처음 줄 수로 다 보이면 없음, 남으면 남은 수, 다 펼치면 접기', () => {
    expect(moreLabel(5, 5, 5)).toBeNull();
    expect(moreLabel(7, 7, 5)).toBeNull();
    expect(moreLabel(179, 5, 5)).toBe('더 보기 · 174종목 남음');
    expect(moreLabel(1200, 5, 5, '건')).toBe('더 보기 · 1,195건 남음');
    expect(moreLabel(40, 40, 5)).toBe('앞 5종목만 보기');
  });

  it('누르면 step 줄씩 펴고 끝을 넘지 않으며, 다 펼친 뒤 누르면 앞 몇 줄로', () => {
    expect(nextShown(179, 5, 5, 30)).toBe(35);
    expect(nextShown(40, 35, 5, 30)).toBe(40);
    expect(nextShown(40, 40, 5, 30)).toBe(5);
  });
});
