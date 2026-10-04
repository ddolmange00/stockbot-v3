<script lang="ts">
  /**
   * §16 `decision_evidence` — 러너가 결정 링크마다 각인한 수·표지와 루트가 읽은 시장 기록 id 를, 결정이 내려진 계좌(실행 장소)별로
   * 그대로 보인다. 값·판정을 만들지 않는다: 수의 이름은 사전(`tapeNumber`, 모르는 이름은 원 label), 표지는 값이 아니라
   * 상태(`tapeState`, 사유가 있으면 `tapeReason`), 원핫 label 은 범주(`tapeCategory`), 러너가 남기지 않는 값은 서버 `gaps` 문장 그대로.
   * 모의 계좌의 결정은 Shadow 와 합치지 않는다(서버 venue 판정).
   */
  import type { DecisionEvidence } from '../../data/runtime';
  import { say } from '../../glossary';
  import { decimalText } from '../../pages/auto/view';
  import Term from '../../widgets/Term.svelte';

  let { evidence, stamp }: { evidence: DecisionEvidence; stamp: (iso: string | null) => string } = $props();
</script>

{#if evidence.groups.length === 0}
  <p class="dim">러너가 남긴 결정 링크 없음</p>
{/if}
{#each evidence.groups as g (g.account_id)}
  <section class="group" aria-label={`${say('venue', g.venue_kind, g.venue_kind)} ${g.account_id}`}>
    <p class="gh"><Term domain="venue" code={g.venue_kind} /> <span class="mono dim">{g.account_id}</span>{#if g.blank_reason} <span class="dim">· {g.blank_reason}</span>{/if}</p>
    <ol class="links">
      {#each g.links as l (l.link_id)}
        <li>
          <p class="lh"><Term domain="tapeKind" code={l.kind} />{#if l.decided_at} <span class="dim">· {stamp(l.decided_at)}</span>{/if} <span class="dim tnum">· 순번 {l.engine_delivery_seq}</span></p>
          {#if l.numbers === null}
            <p class="warn">이 링크의 항목을 읽지 못함</p>
          {:else if l.numbers.length}
            <dl class="nums">
              {#each l.numbers as n (n.label)}
                <div>
                  {#if n.state}
                    <dt>{say('tapeNumber', n.subject, n.subject ?? n.label)}</dt>
                    <dd><Term domain="tapeState" code={n.state} />{#if n.reason} <span class="dim">· <Term domain="tapeReason" code={n.reason} /></span>{/if}</dd>
                  {:else if n.category}
                    <dt>{say('tapeNumber', n.subject, n.subject ?? n.label)}</dt>
                    <dd><Term domain="tapeCategory" code={n.category} /></dd>
                  {:else}
                    <dt><Term domain="tapeNumber" code={n.label} /></dt>
                    <dd class="tnum">{decimalText(n.value)}</dd>
                  {/if}
                </div>
              {/each}
            </dl>
          {/if}
          {#if l.root && l.market_fact_ids}
            <details class="facts">
              <summary>결정이 읽은 시장 기록 {l.market_fact_ids.length}건 · 값은 러너 DB 에 없음</summary>
              <ul class="mono">
                {#each l.market_fact_ids as fact (fact)}<li>{fact}</li>{/each}
              </ul>
            </details>
          {/if}
          {#each l.defects as defect, i (i)}<p class="warn">{defect}</p>{/each}
        </li>
      {/each}
    </ol>
  </section>
{/each}
{#if evidence.truncated}<p class="dim">최근 {evidence.cap}개 링크만 실음 — 그보다 오래된 링크는 빠짐</p>{/if}
{#if evidence.gaps.length}
  <details class="gaps">
    <summary>러너가 결정 링크에 남기지 않는 값 {evidence.gaps.length}</summary>
    <ul>
      {#each evidence.gaps as gap (gap.field)}<li>{gap.reason}</li>{/each}
    </ul>
  </details>
{/if}

<style>
  .group + .group {
    margin-top: 14px;
  }

  .gh {
    margin-bottom: 6px;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .links {
    display: grid;
    gap: 12px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .lh {
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .nums {
    display: grid;
    margin: 4px 0 0;
  }

  .nums div {
    display: grid;
    grid-template-columns: 168px minmax(0, 1fr);
    gap: 12px;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  dt {
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  .warn {
    font-size: var(--fs-13);
    color: var(--warn);
    overflow-wrap: anywhere;
  }

  summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .facts,
  .gaps {
    margin-top: 6px;
  }

  .facts ul,
  .gaps ul {
    margin: 4px 0 0;
    padding-left: 16px;
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .gaps {
    margin-top: 12px;
  }
</style>
