<script lang="ts">
  /**
   * 시스템 › 요청·알림 — TERDIEN 시안 SysRequests(10-19): 요약 한 줄 → 조치 요청(행 → P-12) → 러너 경보(근거 접기) → 셸 경보.
   * 원천: 조치 요청·셸 경보 = `ui.safety.v1`(owner_requests · alerts), 러너 경보 = `ui.runtime_health.v1 alerts`(원장 값 그대로).
   * 시안의 처리·반려·요청 만들기 · 대상·요청자 열은 계약이 없어 계약 공백으로 등록한다.
   */
  import type { OwnerRequestItem } from '../../data/contracts';
  import { desk } from '../../data/client.svelte';
  import type { RuntimeHealthData } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import ValueView from '../brief/ValueView.svelte';
  import RequestModal from './RequestModal.svelte';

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

  /** 근거 첫 줄 — 원장 evidence 의 첫 항목(문자열이면 그대로). 경보 코드 칸이 계약에 없어 이것이 무엇의 경보인지 알리는 유일한 서버 글. */
  function lead(evidence: unknown): string | null {
    if (Array.isArray(evidence) && typeof evidence[0] === 'string') return evidence[0];
    if (typeof evidence === 'string') return evidence;
    return null;
  }
  const short = (s: string) => s.slice(0, 12);
</script>

<ContractGap field="시스템 › 요청·알림 › 조치 요청 대상 · 요청자 · 상태 · 처리 기록" reason="ui.safety.v1 owner_requests.items = id · title · severity · since 만" />
<ContractGap field="시스템 › 요청·알림 › [처리] · [반려] · [요청 만들기]" reason="요청 원장 쓰기 계약 없음" />
<ContractGap field="시스템 › 요청·알림 › 러너 경보 코드 · 대상" reason="ui.runtime_health.v1 alerts = alert_id 해시 · 등급 · 상태 · 근거 원문만(코드·대상 칸 없음)" />

<p class="sum">
  <span class="dot {(reqs?.open ?? 0) > 0 || openAlerts > 0 ? 'warn' : 'ok'}" aria-hidden="true"></span>
  <span>조치 요청 <b class="m">{reqs?.open ?? reqs?.items.length ?? 0}</b> 대기</span>
  <span class="part">러너 경보 <b class="m">{d.alerts.length}</b>{#if bySeverity.length} ({#each bySeverity as [sev, n], i (sev)}{i > 0 ? ' · ' : ''}<Term domain="alertSeverity" code={sev} /> <span class="m">{n}</span>{/each}){/if} · 열림 <b class="m">{openAlerts}</b></span>
  <span class="part">셸 경보 <b class="m">{shell.length}</b></span>
</p>

<section class="sec" aria-label="조치 요청">
  <h2 class="sh">조치 요청 <span class="mu">{#if reqs}대기 {reqs.open ?? '?'}{#if reqs.attention !== null} · 주의 {reqs.attention}{/if}{:else}셸 안전 모델을 아직 받지 못함{/if}</span></h2>
  {#if reqs && reqs.items.length === 0}<p class="blank">조치 요청 없음</p>{/if}
  {#if reqs?.blank_reason}<p class="blank">{reqs.blank_reason}</p>{/if}
  {#if reqs && reqs.items.length}
    <div class="tw">
      <table class="t m-stack">
        <thead><tr><th>요청</th><th>무엇</th><th>급함</th><th>시작</th></tr></thead>
        <tbody>
          {#each reqs.items as r, i (r.id ?? i)}
            <tr class="link">
              <td class="m"><button type="button" class="rowbtn m" onclick={() => openRequest(r)}>{r.id ?? 'id 없음'}</button></td>
              <td class="wrap m-lead"><button type="button" class="rowbtn" onclick={() => openRequest(r)}>{r.title ?? '제목 없음'}</button></td>
              <td><Term domain="severity" code={r.severity} empty="값 없음" /></td>
              <td class="m">{r.since ? kstStamp(r.since, now.minute) : ''}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<section class="sec" aria-label="러너 경보">
  <h2 class="sh">러너 경보 <span class="mu">마지막 발생 늦은 순 · 원장 값 그대로</span></h2>
  {#if d.alerts.length === 0}<p class="blank">러너 경보 원장에 기록 없음</p>{/if}
  {#if d.alerts.length}
    <div class="tw">
      <table class="t m-stack">
        <thead><tr><th>등급</th><th>근거 첫 줄</th><th>처음</th><th>마지막</th><th class="r">횟수</th><th>상태</th><th class="r">근거</th></tr></thead>
        <tbody>
          {#each d.alerts as a (a.state_dir + a.alert_id)}
            {@const key = a.state_dir + a.alert_id}
            {@const open = expanded.has(key)}
            <tr>
              <td class:wn={a.severity === 'CRITICAL' || a.severity === 'WARNING'}><Term domain="alertSeverity" code={a.severity} /></td>
              <td class="m m-lead" use:tip={`경보 ${a.alert_id}`}>{lead(a.evidence) ?? short(a.alert_id)}</td>
              <td class="m" data-l="처음">{a.first_seen ? kstStamp(a.first_seen, now.minute) : ''}</td>
              <td class="m" data-l="마지막">{a.last_seen ? kstStamp(a.last_seen, now.minute) : ''}</td>
              <td class="r m" data-l="횟수">{a.count}</td>
              <td class:wn={a.state === 'OPEN'}><Term domain="alertState" code={a.state} /></td>
              <td class="r"><button type="button" class="tog" aria-expanded={open} onclick={() => toggle(key)}>{open ? '근거 접기' : '근거'}</button></td>
            </tr>
            {#if open}
              <tr class="ev"><td></td><td colspan="6" class="wrap"><ValueView value={a.evidence} /></td></tr>
            {/if}
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<section class="sec" aria-label="셸 경보">
  <h2 class="sh">셸 경보 <span class="mu">화면 서버</span></h2>
  {#if !safety}<p class="blank">셸 안전 모델을 아직 받지 못함</p>{:else if shell.length === 0}<p class="blank">셸 경보 없음</p>{/if}
  {#if shell.length}
    <div class="tw">
      <table class="t m-stack">
        <thead><tr><th>코드</th><th>내용</th><th>시작</th><th>등급</th></tr></thead>
        <tbody>
          {#each shell as a (a.id ?? a.code)}
            <tr>
              <td class="m" use:tip={a.code}><Term domain="alert" code={a.code} /></td>
              <td class="wrap i2">{a.detail ?? ''}</td>
              <td class="m" use:tip={a.onset_basis === 'FIRST_SEEN' ? '처음 본 시각(임포터)' : a.onset_basis === 'PRODUCER' ? '생산자 발생 시각' : null}>{a.onset ? kstStamp(a.onset, now.minute) : ''}</td>
              <td><Term domain="severity" code={a.severity} empty="값 없음" /></td>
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
  .t tr.ev td {
    padding-top: 2px;
    padding-bottom: 10px;
    font-size: 12px;
    background: var(--s2);
  }
</style>
