/**
 * 캘린더·매크로 탭으로 넘길 날짜 — 오늘 보드 E 달력 팝업의 [자세히 보기](2026-09-27 대표님). 탭이 열리면 그 날짜의 달·날을
 * 골라 두고 비운다(한 번 쓰는 값 — 주소에는 남기지 않는다).
 */
class CalendarFocus {
  day = $state<string | null>(null);
}

export const calendarFocus = new CalendarFocus();
