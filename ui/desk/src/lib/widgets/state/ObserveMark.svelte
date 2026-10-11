<script lang="ts">
  /**
   * 관측 표지 — 러너(자동매매)가 읽지 않는 연구·관측 블록에 붙는 같은 표지 하나(desk ↔ runner parity 2, 2026-10-11).
   * 서버가 그 블록에 실어 보낸 권한 코드(`authority` · `role` · `use`)가 판단 권한 0 목록(`observe.ts`)에 있을 때만 그린다 —
   * 코드가 없거나 모르는 코드면 아무것도 그리지 않는다(화면이 '러너 미사용'을 지어내지 않는다).
   * 보이는 글자는 "관측" 한 단어, 뜻은 올림·누름·포커스로(§4.6 — 주의 문구를 블록마다 늘어놓지 않는다). 블록 머리에 하나만 둔다.
   * `label` = 블록 이름 — 제목 밖에 둘 때만 준다(제목 안에 두면 제목이 이미 이름이라 스크린리더가 두 번 읽는다).
   * `passive` = 누를 수 있는 칸(지표 창 줄 등) 안 — 단추 안 단추를 만들지 않게 점·글자만, 뜻은 그 칸의 접근 이름이 싣는다(`OBSERVE_SR`).
   */
  import { say } from '../../glossary';
  import Mark from './Mark.svelte';
  import { observeOnly } from './observe';

  let { code, label = null, passive = false }: { code: string | null | undefined; label?: string | null; passive?: boolean } = $props();

  const reason = $derived(`관측·연구용 — 러너(자동매매)는 진입·사이징·청산에 쓰지 않음 · 서버 표기 ${say('authority', code ?? '', code ?? '')}`);
</script>

{#if observeOnly(code)}
  <Mark tone="observe" text="관측" {label} {reason} {passive} />
{/if}
