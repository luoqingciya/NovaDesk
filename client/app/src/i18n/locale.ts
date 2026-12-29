import type { Locale } from "./types";

export const LOCALE_STORAGE_KEY = "novadesk.locale";
export const APP_VERSION_LABEL = `v${typeof __APP_VERSION__ === "string" ? __APP_VERSION__ : "0.1.0-Beta.7"}`;

export function detectInitialLocale(explicit?: Locale): Locale {
  if (explicit === "zh-CN" || explicit === "en-US") {
    return explicit;
  }
  try {
    const saved =
      typeof window !== "undefined" ? window.localStorage.getItem(LOCALE_STORAGE_KEY) : null;
    if (saved === "zh-CN" || saved === "en-US") {
      return saved;
    }
  } catch {
    // Ignore storage read errors in restricted environments
  }
  if (typeof navigator !== "undefined" && typeof navigator.language === "string") {
    if (navigator.language.toLowerCase().startsWith("zh")) {
      return "zh-CN";
    }
    return "en-US";
  }
  return "zh-CN";
}

export function persistLocale(locale: Locale): void {
  try {
    if (typeof window !== "undefined") {
      window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
    }
  } catch {
    // Ignore storage write errors in restricted environments
  }
}
