/**
 * 알림 센터 셸 상태(DESK-1018 §3.4) — 종 숫자 · 드로어 · 브라우저 알림. 판정은 서버(`ui.alert_feed.v1`), 여기는 보기 상태만:
 *  - 본 시각(이 브라우저의 보기 상태, §2.3 "브라우저 저장 = 보기 설정만"): 종 숫자 = 그 뒤에 생긴 묶음 수. 처음 받은 응답에서 기준점이 없으면
 *    지금 최신으로 조용히 심는다 — 부팅 · 첫 방문 때 이미 있던 사건으로 울리지 않는다. 드로어를 열면 지금 최신으로 옮긴다.
 *  - 브라우저 알림(선택): ①② 새 묶음이 생겼고 탭이 숨어 있을 때만. 켤 때 한 번 허락을 묻고, 거절되면 다시 묻지 않는다. 끄기는 드로어 아래 · 명령 팔레트.
 * 알림은 주문을 내지 않는다(§1.3 IBKR 반영 — 표시 · 브라우저 알림만).
 */
import { desk } from '../data/client.svelte';
import { mergeMarkets, newestAt, notifies, unseenCount, type AlertFeedData, type AlertGroup } from '../data/alertFeed';
import { say } from '../glossary';
import { readString, writeString } from '../storage';

const SEEN_KEY = 'alerts.seenAt';
const NOTIFY_KEY = 'alerts.notify';

export type NotifyState = 'off' | 'on' | 'denied' | 'unsupported';

function supported(): boolean {
  return typeof window !== 'undefined' && 'Notification' in window;
}

function initialNotify(): NotifyState {
  if (!supported()) return 'unsupported';
  const saved = readString(NOTIFY_KEY);
  if (saved === 'denied' || Notification.permission === 'denied') return 'denied';
  return saved === 'on' && Notification.permission === 'granted' ? 'on' : 'off';
}

class AlertCentre {
  /** 마지막으로 본 시각(RFC 3339, 서버 `last_at` 과 같은 꼴). null = 아직 심지 않음. */
  seenAt = $state<string | null>(readString(SEEN_KEY));
  notify = $state<NotifyState>(initialNotify());
  /** 브라우저 알림을 이미 띄운 기준점(이 탭 수명만) — 처음 받은 응답의 최신으로 시작한다. */
  private notifiedAt: string | null = null;
  private primed = false;

  /** 두 시장 데이터(받은 것만). */
  get feeds(): (AlertFeedData | null)[] {
    return [desk.alertFeedKr.env?.data ?? null, desk.alertFeedUs.env?.data ?? null];
  }

  get groups(): AlertGroup[] {
    return mergeMarkets(this.feeds);
  }

  get unseen(): number {
    return unseenCount(this.groups, this.seenAt);
  }

  /** 새 응답마다 부른다(TopBar 의 $effect): 기준점 심기 · 숨은 탭 알림. */
  observe(): void {
    const groups = this.groups;
    const newest = newestAt(groups);
    // 두 시장 모두 한 번은 답했을 때(받음 또는 실패) — 늦게 온 시장의 부팅 사건이 새 사건으로 세이지 않게.
    const settled = [desk.alertFeedKr, desk.alertFeedUs].every((s) => s.kind === 'ready' || s.kind === 'error' || s.env !== null);
    if (!settled) return;
    if (this.seenAt === null && newest !== null) this.markSeen(newest);
    if (!this.primed) {
      this.primed = true;
      this.notifiedAt = newest;
      return;
    }
    if (this.notify !== 'on' || typeof document === 'undefined' || !document.hidden) {
      if (newest !== null && (this.notifiedAt === null || newest > this.notifiedAt)) this.notifiedAt = newest;
      return;
    }
    const fresh = groups.filter((g) => notifies(g) && g.last_at !== null && (this.notifiedAt === null || g.last_at > this.notifiedAt));
    for (const g of fresh.slice(0, 3)) {
      const head = g.members[0];
      const who = [head.name, head.symbol].filter((v) => v !== null).join(' ');
      try {
        new Notification(`${say('alertTier', g.tier_code)} · ${say('alertKind', g.kind)}${g.count > 1 ? ` ×${g.count}` : ''}`, {
          body: `${who ? `${who} — ` : ''}${head.text}`,
          tag: g.key,
        });
      } catch {
        // 알림을 띄우지 못해도 종과 드로어가 같은 사실을 보인다.
      }
    }
    if (newest !== null) this.notifiedAt = newest;
  }

  /** 드로어를 열 때 — 지금 최신까지 본 것으로. */
  markSeen(at: string | null = newestAt(this.groups)): void {
    if (at === null) return;
    this.seenAt = at;
    writeString(SEEN_KEY, at);
  }

  /** 브라우저 알림 켜기 · 끄기 — 켤 때 한 번만 허락을 묻는다(사용자 동작 안에서 불러야 한다). */
  async toggleNotify(): Promise<void> {
    if (this.notify === 'unsupported' || this.notify === 'denied') return;
    if (this.notify === 'on') {
      this.notify = 'off';
      writeString(NOTIFY_KEY, null);
      return;
    }
    const permission = Notification.permission === 'default' ? await Notification.requestPermission() : Notification.permission;
    if (permission === 'granted') {
      this.notify = 'on';
      writeString(NOTIFY_KEY, 'on');
    } else {
      this.notify = 'denied';
      writeString(NOTIFY_KEY, 'denied');
    }
  }
}

export const alertCentre = new AlertCentre();

export const NOTIFY_LABEL: Record<NotifyState, string> = {
  on: '켜짐 — 탭이 숨어 있을 때 보유 보호 · 보유 사건',
  off: '꺼짐',
  denied: '브라우저가 거절함 — 브라우저 사이트 설정에서 허용해야 함',
  unsupported: '이 브라우저는 알림을 지원하지 않음',
};
