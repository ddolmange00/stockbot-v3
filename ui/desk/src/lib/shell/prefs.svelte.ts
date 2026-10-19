/**
 * 화면 설정(이 브라우저만) — 테마(라이트 = 기본 · 다크 · 시스템)와 모션 줄이기(§9 ML-081 "모든 효과를 한 번에 가라앉히는 스위치").
 * 저장값이 없으면 라이트다(2026-10-07 대표님 "주로 밝게 쓴다"). index.html 의 첫 페인트 스크립트가 같은 키를 읽어 깜빡임 없이 적용한다.
 */
import { readString, writeString } from '../storage';

export type ThemePref = 'dark' | 'light' | 'system';

function apply(theme: ThemePref, reduce: boolean): void {
  const root = document.documentElement;
  if (theme === 'dark') delete root.dataset.theme;
  else root.dataset.theme = theme;
  if (reduce) root.dataset.motion = 'reduce';
  else delete root.dataset.motion;
}

class Prefs {
  theme = $state<ThemePref>(
    (() => {
      const t = readString('theme');
      return t === 'dark' || t === 'system' ? t : 'light';
    })(),
  );
  reduceMotion = $state(readString('motion') === 'reduce');
  /** T4 시계의 시간대 — 시계와 세션 칩 어느 쪽을 눌러도 KST ↔ ET(§4.2). */
  clockZone = $state<'KST' | 'ET'>(readString('clockZone') === 'ET' ? 'ET' : 'KST');

  toggleClockZone(): void {
    this.clockZone = this.clockZone === 'KST' ? 'ET' : 'KST';
    writeString('clockZone', this.clockZone);
  }

  cycleTheme(): void {
    this.setTheme(this.theme === 'dark' ? 'light' : this.theme === 'light' ? 'system' : 'dark');
  }

  /** 테마를 고른다. 저장값이 없으면 라이트이므로 다크도 값으로 남긴다(예전 다크 = 저장 지움 → 새로고침하면 라이트로 돌아가던 결함). */
  setTheme(theme: ThemePref): void {
    this.theme = theme;
    writeString('theme', theme === 'light' ? null : theme);
    apply(this.theme, this.reduceMotion);
  }

  toggleMotion(): void {
    this.reduceMotion = !this.reduceMotion;
    writeString('motion', this.reduceMotion ? 'reduce' : null);
    apply(this.theme, this.reduceMotion);
  }
}

export const prefs = new Prefs();

export const THEME_LABEL: Record<ThemePref, string> = { dark: '다크', light: '라이트', system: '시스템' };
