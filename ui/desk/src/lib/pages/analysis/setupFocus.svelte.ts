/**
 * 셋업 검색 행 → 종목분석 차트로 넘어갈 때 강조할 셋업(plan/UI.md §5.3 셋업 "행 → 종목분석 차트(셋업 겹침 켬, 그 셋업 강조)").
 * 주소에 남기지 않는 이동 순간의 안내 — 그 종목을 보는 동안만 쓰이고, 다른 종목으로 가거나 종목분석을 떠나거나 [강조 해제]면 잊는다.
 * 값은 고른 행의 서버 셋업·타이밍(키 = `setupKey`)과 그 이름 글뿐이다.
 */
import { setupKey } from '../../data/setups';
import { overlayPrefs, toggleOverlay } from './overlayPrefs.svelte';
import { setupName } from './setups';

export interface SetupFocusTarget {
  market: string;
  symbol: string;
  /** `setupKey(setup, timing)` — 차트 겹침 item 과 같은 키. */
  key: string;
  /** 범례에 쓰는 이름(`셋업(타이밍)` 용어집 말). */
  name: string;
}

class SetupFocus {
  target = $state.raw<SetupFocusTarget | null>(null);

  /** 셋업 검색 행을 눌렀을 때 — 강조할 셋업을 걸고, 셋업 겹침이 꺼져 있으면 켠다(명세 "셋업 겹침 켬"). */
  set(market: string, symbol: string, row: { setup: string; timing: string }): void {
    this.target = { market, symbol, key: setupKey(row.setup, row.timing), name: setupName(row) };
    if (!overlayPrefs.setups) toggleOverlay('setups');
  }

  /** 이 종목에 걸린 강조(없으면 null). */
  of(market: string | null | undefined, symbol: string | null | undefined): SetupFocusTarget | null {
    const t = this.target;
    return t && t.market === market && t.symbol === symbol ? t : null;
  }

  /** 다른 종목을 보게 되면 잊는다(같은 종목이면 그대로). */
  retain(market: string | null | undefined, symbol: string | null | undefined): void {
    if (this.target && this.of(market, symbol) === null) this.target = null;
  }

  clear(): void {
    this.target = null;
  }
}

export const setupFocus = new SetupFocus();
