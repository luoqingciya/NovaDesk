import { useEffect, useState } from "react";

export type Theme = "system" | "light" | "dark";

function read(key: string) {
  try { return localStorage.getItem(key); } catch { return null; }
}

function write(key: string, value: string) {
  try { localStorage.setItem(key, value); } catch { /* Preferences remain in memory. */ }
}

export function useAppearance() {
  const [theme, setTheme] = useState<Theme>(() => {
    const saved = read("novadesk.theme");
    return saved === "light" || saved === "dark" ? saved : "system";
  });
  const [compact, setCompact] = useState(() => read("novadesk.compact") === "true");

  useEffect(() => {
    const media = window.matchMedia?.("(prefers-color-scheme: dark)");
    function apply() {
      const resolved = theme === "system" ? (media?.matches ? "dark" : "light") : theme;
      document.documentElement.dataset.theme = resolved;
      document.documentElement.style.colorScheme = resolved;
    }
    apply();
    media?.addEventListener?.("change", apply);
    return () => media?.removeEventListener?.("change", apply);
  }, [theme]);

  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key === "novadesk.theme") {
        setTheme(e.newValue === "light" || e.newValue === "dark" ? e.newValue : "system");
      } else if (e.key === "novadesk.compact") {
        setCompact(e.newValue === "true");
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);

  return {
    theme,
    compact,
    changeTheme(next: Theme) {
      write("novadesk.theme", next);
      setTheme(next);
    },
    toggleCompact() {
      write("novadesk.compact", String(!compact));
      setCompact(!compact);
    },
  };
}
