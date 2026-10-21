<script lang="ts">
  /**
   * 서버가 칸(zone)까지 정해 보낸 계약 공백 묶음 — 메인 화면에는 그리지 않고 시스템 › 계약 공백 목록에만 등록한다(FIX-1021 B6 — 정민님 10-21
   * "계약 공백은 왜 이렇게 많지": 생산자 없는 칸은 만들거나 화면에서 지운다, 공백 목록은 한 곳에만). 옛 "아직 없는 〈무엇〉 n" 접힘 줄은 지웠다.
   */
  import ContractGap from './ContractGap.svelte';

  let {
    gaps,
    label = (field: string) => field,
  }: {
    gaps: readonly { field: string; reason: string }[];
    /** 필드 이름 → 화면 말. */
    label?: (field: string) => string;
  } = $props();
</script>

{#each gaps as g (g.field)}<ContractGap field={label(g.field)} reason={g.reason} />{/each}
