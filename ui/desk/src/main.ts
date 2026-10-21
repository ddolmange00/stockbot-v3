/**
 * 진입점 — 데이터 Worker 를 첫 프레임 전에 띄워 부팅 요청이 스플래시와 병렬로 시작되게 한 뒤 셸을 마운트한다.
 * 서체는 로컬(Pretendard 가변 동적 서브셋 · JetBrains Mono)만 쓴다.
 */
import '@fontsource/jetbrains-mono/latin-400.css';
import '@fontsource/jetbrains-mono/latin-500.css';
import '@fontsource/jetbrains-mono/latin-600.css';
import 'pretendard/dist/web/variable/pretendardvariable-dynamic-subset.css';
import './lib/tokens.css';
import './lib/base.css';
import './lib/mobile.css';
import { mount } from 'svelte';
import App from './App.svelte';
import { startData } from './lib/data/client.svelte';
import { loadRegistry } from './lib/reasons.svelte';
import type { FixtureVariant } from './lib/data/protocol';
import { now } from './lib/now.svelte';
import { router } from './lib/router.svelte';
import { overlays } from './lib/shell/overlay.svelte';

/**
 * FIXTURE 모드 = 개발 빌드(`vite dev`)의 `?fixtures=1|a|b` 뿐(1 = a). 운영 빌드는 이 쿼리를 무시하고 예제 코드도 번들에 없다.
 * 서버 실패 시 예제로 대체하는 경로는 없다.
 */
function fixtureVariant(): FixtureVariant | null {
  if (!import.meta.env.DEV) return null;
  const v = new URLSearchParams(location.search).get('fixtures');
  return v === '1' || v === 'a' ? 'a' : v === 'b' ? 'b' : null;
}

/**
 * 개발 빌드 전용 `?fixtureDelay=<ms>`(FIXTURE 모드에서만, 최대 10초) — 브리핑 주제의 예제 도착을 늦춰 골격(400ms 뒤) → 값
 * 전환과 레이아웃 이동(CLS)을 확인 스크립트가 재현하게 한다. 운영 빌드는 이 쿼리를 무시한다.
 */
function fixtureDelayMs(): number {
  if (!import.meta.env.DEV || fixture === null) return 0;
  const ms = Number(new URLSearchParams(location.search).get('fixtureDelay'));
  return Number.isFinite(ms) && ms > 0 ? Math.min(ms, 10_000) : 0;
}

const fixture = fixtureVariant();

startData(fixture, fixtureDelayMs());
// 사유 사전(정적 자산 — 초기 JS 예산 밖)을 부팅 요청과 나란히 받는다. 스플래시는 사전이 오거나 실패할 때 걷힌다.
void loadRegistry();
router.init(fixture);
now.start();
document.documentElement.toggleAttribute('data-doc-hidden', document.hidden);

// 개발 빌드 전용 — 확인 스크립트가 오버레이(P-06 이벤트 · P-07 섹터 퀵 모달 등)를 id 로 바로 열 수 있게. 운영 번들에는 없다.
if (import.meta.env.DEV) Object.assign(window, { __deskDev: { overlays } });

const target = document.getElementById('app');
if (!target) throw new Error('#app 요소가 없습니다');

export default mount(App, { target });
