/**
 * 폰 폭(≤ 760px — `mobile.css` · 셸의 폰 경계와 같은 값)을 반응형으로 — 폰은 한 항목 한 생각(정민님 2026-10-26 "모바일은 화면이 작으니 모든
 * 정보를 조밀조밀 보여줄 필요가 없을거같다 눈만 아프고 전달도 안되더라"): 큰 이름 + 회색 한 줄 | 큰 숫자 하나(`widgets/PhoneRow`), 나머지는
 * 눌러서 시트(`shell/Sheet` + `widgets/FactList`). 구조가 바뀌는 자리는 `{#if phone.current}` 로 폰 마크업을 고르고, 데스크 폭은 옛
 * 마크업을 그대로 그린다(데스크 화면은 바뀌지 않는다). `isPhone()`(motion.ts)은 한 번 읽기라 전환 · 분기 표시에는 이것을 쓴다.
 */
import { MediaQuery } from 'svelte/reactivity';

export const phone = new MediaQuery('(max-width: 760px)', false);
