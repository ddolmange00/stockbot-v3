<script lang="ts">
  /**
   * P-13 리포트·지식 드로어 — plan/UI.md §6 · TERDIEN 시안 OvItem(10-19): 머리(종류 · 제목) → 핵심 사실 격자(종목 · 증권사 · 날짜 · 목표가 · 의견 · 본문)
   * → 요약(핵심 · 수치 · 위험 · 근거) → 파일(원본 · 보관 경로 · 해시 · 등록) → [종목분석]. 값은 열려 있는 §21 주제(`ui.report_library.v1` · `ui.knowledge.v1`)에서
   * id 로 찾는다(따로 요청하지 않음). 원문 PDF 는 서빙하지 않는다 — 보관 경로만 보인다(열람은 로컬 파일).
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import Drawer from '../../shell/Drawer.svelte';
  import { overlays, type OverlayEntry } from '../../shell/overlay.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import LibraryItemBody from '../library/LibraryItemBody.svelte';

  let { entry, source, id }: { entry: OverlayEntry; source: 'knowledge' | 'library'; id: string } = $props();

  $effect(() => demandTopics('atlas-p13', [source === 'knowledge' ? 'atlasKnowledge' : 'atlasLibrary']));

  const record = $derived(source === 'library' ? (desk.atlasLibrary.env?.data.items.find((r) => r.file_sha256 === id) ?? null) : null);
  const item = $derived(source === 'knowledge' ? (desk.atlasKnowledge.env?.data.items.find((r) => r.item_id === id) ?? null) : null);
  const loaded = $derived(source === 'library' ? desk.atlasLibrary.env !== null : desk.atlasKnowledge.env !== null);
  const title = $derived(record ? (record.title ?? record.source_file) : item ? item.title : '자료');
  /** 종목분석으로 — 국장 리포트는 KR(자료실 행에 시장 칸이 없음), 지식 항목은 서버 market. */
  const target = $derived(record?.symbol ? { market: 'KR', code: record.symbol } : item?.symbol ? { market: item.market ?? 'KR', code: item.symbol } : null);
  function openAnalysis() {
    if (!target) return;
    overlays.close(entry.id, false);
    router.navigate(analysisPath(target.market, target.code));
  }
</script>

<Drawer {entry} {title}>
  {#snippet subtitle()}<span class="kd">{source === 'library' ? '리포트' : '지식'}</span> <span class="m mu">{id.slice(0, 16)}</span>{/snippet}
  {#if !loaded}
    <SkLines lines={5} label="자료" />
  {:else if record}
    <LibraryItemBody {record} />
  {:else if item}
    <LibraryItemBody {item} />
  {:else}
    <p class="mu">이 {source === 'library' ? '기록' : '항목'}이 지금 목록에 없음 — 갱신으로 빠졌거나 응답 상한 밖</p>
  {/if}
  {#snippet footer()}
    {#if target}<button type="button" class="btn pri" onclick={openAnalysis}>종목분석</button>{/if}
  {/snippet}
</Drawer>

<style>
  .m {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }
  .mu {
    color: var(--ink3);
  }
  .kd {
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--s3);
    font-size: 12px;
    color: var(--ink2);
  }
  .btn {
    height: 32px;
    padding: 0 14px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    background: none;
    font: inherit;
    color: var(--ink);
    cursor: pointer;
  }
  .btn.pri {
    border-color: var(--ink);
    background: var(--ink);
    color: var(--bg);
  }
  .btn:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
</style>
