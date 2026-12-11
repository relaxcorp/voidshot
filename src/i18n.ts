import { invoke } from "@tauri-apps/api/core";

// English is the source text; this maps it to Russian. Missing keys fall back
// to English, so an untranslated string is visible but never broken.
const RU: Record<string, string> = {
  // overlay
  "Drag to select a region · Esc to cancel": "Выдели область · Esc — отмена",
  "Drag to copy a region · Esc to cancel": "Выдели область, она сразу скопируется · Esc — отмена",
  "Drag over text to copy it · Esc to cancel": "Выдели текст, он скопируется · Esc — отмена",
  "Drag to adjust · pick a tool · Enter to copy": "Тяни, чтобы поправить · выбери инструмент · Enter — скопировать",
  "Type your note, then press Esc or click away": "Напиши текст, потом Esc или клик мимо",
  "Select a region first": "Сначала выдели область",
  "Reading text…": "Читаю текст…",
  "Text copied ({n} chars)": "Текст скопирован ({n} симв.)",
  "Could not read text: {e}": "Не получилось прочитать текст: {e}",
  "Failed: {e}": "Ошибка: {e}",
  "Capture failed — frame is incomplete": "Скрин не получился, кадр неполный",
  "Startup failed: {e}": "Не запустилось: {e}",
  // toolbar
  "Move / resize": "Двигать и менять размер",
  "Redact — irreversible": "Замазать насовсем",
  Rectangle: "Прямоугольник",
  Ellipse: "Овал",
  Arrow: "Стрелка",
  Line: "Линия",
  Pen: "Карандаш",
  Highlighter: "Маркер",
  Text: "Текст",
  "Numbered step": "Номер шага",
  Blur: "Размытие",
  Mosaic: "Мозаика",
  Solid: "Заливка",
  "Drag to move the toolbar": "Потяни, чтобы сдвинуть панель",
  Colour: "Цвет",
  "Stroke width": "Толщина",
  "Redaction style": "Вид замазки",
  "Redaction strength": "Сила замазки",
  Undo: "Отменить",
  Redo: "Вернуть",
  "Copy text": "Скопировать текст",
  "Pin on top": "Закрепить поверх окон",
  Save: "Сохранить",
  Copy: "Скопировать",
  Cancel: "Отмена",
  // pin
  "drag · double-click copy · Esc close": "тяни · двойной клик — копия · Esc — закрыть",
  "Pinned screenshot": "Закреплённый скрин",
  // settings
  "Voidshot — Settings": "Voidshot — Настройки",
  "Region, then edit": "Область и редактор",
  "Whole screen, saved and copied": "Весь экран в папку и в буфер",
  "Region, copied on release": "Область сразу в буфер",
  "Active window, copied": "Активное окно в буфер",
  "Text in a region, copied": "Текст из области в буфер",
  Saving: "Сохранение",
  Folder: "Папка",
  "Empty means Pictures\\Voidshot": "Пусто — Изображения\\Voidshot",
  "Pictures\\Voidshot": "Изображения\\Voidshot",
  Format: "Формат",
  "JPEG quality": "Качество JPEG",
  "Ctrl+S skips the dialog": "Ctrl+S без диалога",
  "Ctrl+Shift+S still asks where": "Ctrl+Shift+S всё равно спросит куда",
  "Copy when saving": "Копировать при сохранении",
  Redaction: "Замазка",
  Style: "Вид",
  "All three throw the pixels away": "Все три выкидывают пиксели насовсем",
  "Box padding": "Запас рамки",
  "Hides how long the hidden text was": "Прячет, какой длины был скрытый текст",
  System: "Система",
  Language: "Язык",
  Auto: "Авто",
  "Start with Windows": "Запуск вместе с Windows",
  "Work over admin windows": "Работать в админ-окнах",
  "Runs as administrator so PrtSc works over Task Manager and the like. Windows asks on every start":
    "Запускается от администратора, чтобы PrtSc работал в диспетчере задач и похожих окнах. Windows спрашивает при каждом запуске",
  "Magnifier while selecting": "Лупа при выделении",
  "Extra shortcut": "Доп. сочетание",
  Editor: "Редактор",
  "Draw outside the selection": "Рисовать вне выделения",
  "Only the selection is copied or saved": "Копируется и сохраняется только выделенная область",
  Hints: "Подсказки",
  "Prompts and notices at the bottom of the screen": "Подсказки и сообщения внизу экрана",
  "Compact toolbar": "Компактная панель",
  "Only text, pin, save, copy and cancel; the arrow opens the rest":
    "Только текст, закрепить, сохранить, копировать и отмена; стрелка открывает остальное",
  "Show all tools": "Показать все инструменты",
  "Hide tools": "Скрыть инструменты",
  "Click a shortcut to change it": "Кликни по сочетанию, чтобы сменить",
  "Press keys…": "Жми клавиши…",
  "Esc cancels · Backspace turns the mode off": "Esc — отмена · Backspace — выключить режим",
  "Off": "Выкл",
  "{k} is already used by another mode": "{k} уже занято другим режимом",
  "Optional, on top of PrtSc. Click and press keys": "Необязательно, в дополнение к PrtSc. Кликни и нажми клавиши",
  None: "Нет",
  Saved: "Сохранено",
};

let russian = false;

/** Ask the backend: it resolves "auto" against the Windows display language. */
export async function loadLanguage(): Promise<void> {
  try {
    russian = (await invoke<string>("ui_language")) === "ru";
  } catch {
    russian = navigator.language.toLowerCase().startsWith("ru");
  }
  document.documentElement.lang = russian ? "ru" : "en";
}

export function t(en: string, vars: Record<string, string | number> = {}): string {
  let s = (russian && RU[en]) || en;
  for (const [k, v] of Object.entries(vars)) s = s.replace(`{${k}}`, String(v));
  return s;
}

/**
 * Translate static markup: `data-i18n` swaps the text, `data-i18n-title` and
 * `data-i18n-ph` the title and placeholder. The English original is kept on
 * the element so switching back works without a reload.
 */
export function translateDom(root: ParentNode = document): void {
  root.querySelectorAll<HTMLElement>("[data-i18n]").forEach((el) => {
    el.dataset.en ??= el.textContent ?? "";
    el.textContent = t(el.dataset.en);
  });
  root.querySelectorAll<HTMLElement>("[data-i18n-title]").forEach((el) => {
    el.title = t(el.dataset.i18nTitle ?? "");
  });
  root.querySelectorAll<HTMLInputElement>("[data-i18n-ph]").forEach((el) => {
    el.placeholder = t(el.dataset.i18nPh ?? "");
  });
}
