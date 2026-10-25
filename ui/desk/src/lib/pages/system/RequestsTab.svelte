<script lang="ts">
  /**
   * 시스템 › 요청·알림 — TERDIEN 시안 SysRequests(10-19): 요약 한 줄 → 조치 요청(행 → P-12) → 러너 경보(근거 접기) → 화면 서버 경보.
   * 원천: 조치 요청 · 화면 서버 경보 = `ui.safety.v1`(owner_requests · alerts), 러너 경보 = `ui.runtime_health.v1 alerts`(원장 값 그대로).
   * 2026-10-26 정민님 폰 점검: 요청 id · 경보 원장 문자열(sla:… · paper_manual:…) · 해시는 보이지 않는다 — 근거 문자열의 지표 · 관측값 ·
   * 기준값 · 종목을 한국어로 옮긴다(`words.ts alertWords`). 등급 · 상태 · 횟수는 원장 값 그대로.
   */
  import type { OwnerRequestItem } from '../../data/contracts';
  import { desk } from '../../data/client.svelte';
  import type { RuntimeHealthData } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { requestTitle } from '../../shell/requestTitle';
  import Term from '../../widgets/Term.svelte';
  import RequestModal from './RequestModal.svelte';
  import { alertWords } from './words';

  let { d }: { d: RuntimeHealthData } = $props();

  const safety = $derived(desk.safety.env?.data ?? null);
  const reqs = $derived(safety?.owner_requests ?? null);
  const shell = $derived(safety?.alerts ?? []);

  let picked = $state<OwnerRequestItem | null>(null);
  let modalOpen = $state(false);
  function openRequest(r: OwnerRequestItem) {
    picked = r;
    modalOpen = true;
  }

  let expanded = $state<Set<string>>(new Set());
  function toggle(key: string) {
    const next = new Set(expanded);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    expanded = next;
  }

  const bySeverity = $derived.by(() => {
    const m = new Map<string, number>();
    for (const a of d.alerts) m.set(a.severity, (m.get(a.severity) ?? 0) + 1);
    return [...m.entries()];
  });
  const openAlerts = $derived(d.alerts.filter((a) => a.state === 'OPEN').length);
  const alerts = $derived(d.alerts.map((a) => ({ a, w: alertWords(a.evidence) })));
</script>

<p class="sum">
  <span class="dot {(reqs?.open ?? 0) > 0 || openAlerts > 0 ? 'warn' : 'ok'}" aria-hidden="true"></span>
  <span>조치 요청 <b class="m">{reqs?.open ?? reqs?.items.length ?? 0}</b>건</span>
  <span class="part">러너 경보 <b class="m">{d.alerts.length}</b>건{#if bySeverity.length} ({#each bySeverity as [sev, n], i (sev)}{i > 0 ? ' · ' : ''}<Term domain="alertSeverity" code={sev} /> <span class="m">{n}</span>{/each}){/if}{#if openAlerts !== d.alerts.length} · 열림 <b class="m">{openAlerts}</b>{/if}</span>
  {#if shell.length}<span class="part">화면 서버 경보 <b class="m">{shell.length}</b>건</span>{/if}
</p>

<section class="sec" aria-label="조치 요청">
  <h2 class="sh">조치 요청{#if reqs?.attention} <span class="mu">주의 {reqs.attention}</span>{/if}</h2>
  {#if !reqs}<p class="blank">조치 요청을 아직 받지 못함</p>{:else if reqs.items.length === 0}<p class="blank">조치 요청 없음</p>{/if}
  {#if reqs?.blank_reason}<p class="blank">{reqs.blank_reason}</p>{/if}
  {#if reqs && reqs.items.length}
    <div class="tw">
      <table class="t m-stack">
        <thead><tr><th>할 일</th><th>급함</th><th>요청 시각</th></tr></thead>
        <tbody>
          {#each reqs.items as r, i (r.id ?? i)}
            <tr class="link">
              <td class="wrap"><button type="button" class="rowbtn" onclick={() => openRequest(r)}>{requestTitle(r.id, r.title) ?? '제목 없는 요청'}</button></td>
              <td class="wn"><Term domain="severity" code={r.severity} empty="" /></td>
              <td class="m" data-l={r.since ? '요청' : undefined}>{r.since ? kstStamp(r.since, now.minute) : ''}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<section class="sec" aria-label="러너 경보">
  <h2 class="sh">러너 경보 <span class="mu">마지막 발생 늦은 순</span></h2>
  {#if d.alerts.length === 0}<p class="blank">러너 경보 없음</p>{/if}
  {#if d.alerts.length}
    <div class="tw">
      <table class="t m-stack">
        <thead><tr><th>경보</th><th>등급</th><th>처음</th><th>마지막</th><th class="r">횟수</th><th>상태</th><th class="r"></th></tr></thead>
        <tbody>
          {#each alerts as { a, w } (a.state_dir + a.alert_id)}
            {@const key = a.state_dir + a.alert_id}
            {@const open = expanded.has(key)}
            {@const more = w.lines.length > 0 || w.rest > 0}
            <tr>
              <td class="wrap"><b class="what">{w.title}</b>{#if w.detail} <span class="i2">{w.detail}</span>{/if}</td>
              <td class:wn={a.severity === 'CRITICAL' || a.severity === 'WARNING'}><Term domain="alertSeverity" code={a.severity} /></td>
              <td class="m" data-l={a.first_seen ? '처음' : undefined}>{a.first_seen ? kstStamp(a.first_seen, now.minute) : ''}</td>
              <td class="m" data-l={a.last_seen ? '마지막' : undefined}>{a.last_seen ? kstStamp(a.last_seen, now.minute) : ''}</td>
              <td class="r m" data-l="횟수">{a.count.toLocaleString('ko-KR')}</td>
              <td class:wn={a.state === 'OPEN'}><Term domain="alertState" code={a.state} /></td>
              <td class="r">{#if more}<button type="button" class="tog" aria-expanded={open} onclick={() => toggle(key)}>{open ? '접기' : '자세히'}</button>{/if}</td>
            </tr>
            {#if open}
              <tr class="ev">
                <td colspan="7" class="wrap">
                  {#each w.lines as line, i (i)}<p>{line}</p>{/each}
                  {#if w.rest > 0}<p class="mu">그 밖의 측정 기록 {w.rest}건</p>{/if}
                </td>
              </tr>
            {/if}
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<section class="sec" aria-label="화면 서버 경보">
  <h2 class="sh">화면 서버 경보</h2>
  {#if !safety}<p class="blank">아직 받지 못함</p>{:else if shell.length === 0}<p class="blank">경보 없음</p>{/if}
  {#if shell.length}
    <div class="tw">
      <table class="t m-stack">
        <thead><tr><th>경보</th><th>내용</th><th>시작</th><th>등급</th></tr></thead>
        <tbody>
          {#each shell as a (a.id ?? a.code)}
            <tr>
              <td><Term domain="alert" code={a.code} /></td>
              <td class="wrap i2">{a.detail ?? ''}</td>
              <td class="m" data-l={a.onset ? '시작' : undefined}>{a.onset ? kstStamp(a.onset, now.minute) : ''}</td>
              <td><Term domain="severity" code={a.severity} empty="" /></td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<RequestModal item={picked} bind:open={modalOpen} blankReason={reqs?.blank_reason ?? null} />

<style>
  .rowbtn {
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    color: var(--ink);
    text-align: left;
    cursor: pointer;
  }
  .rowbtn:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .what {
    font-weight: 500;
  }
  .t tr.ev td {
    padding-top: 2px;
    padding-bottom: 10px;
    font-size: 12px;
    background: var(--s2);
  }
  .t tr.ev p {
    margin: 0;
  }
</style>
