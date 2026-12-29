import { enUS } from "./en-US";
import type { Locale, Messages } from "./types";
import { zhCN } from "./zh-CN";

export type { Locale, LogLevel, Messages } from "./types";
export { detectInitialLocale, LOCALE_STORAGE_KEY, persistLocale } from "./locale";
export { formatConnectionPathLabel } from "./formatters";
export { classifyLogEntry, formatLogEntry } from "./logs";

export const MESSAGES: Record<Locale, Messages> = {
  "zh-CN": zhCN,
  "en-US": enUS,
};
