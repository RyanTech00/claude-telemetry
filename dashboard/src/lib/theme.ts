import { useCallback, useEffect, useState } from "react";

export type ThemeChoice = "dark" | "light" | "system";
export const THEME_KEY = "claude_telemetry_theme";

export function getThemeChoice(): ThemeChoice {
  const v = localStorage.getItem(THEME_KEY);
  return v === "light" || v === "dark" || v === "system" ? v : "dark";
}

function systemPrefersLight(): boolean {
  return window.matchMedia?.("(prefers-color-scheme: light)").matches ?? false;
}

export function resolveTheme(choice: ThemeChoice): "dark" | "light" {
  if (choice === "system") return systemPrefersLight() ? "light" : "dark";
  return choice;
}

/** Apply to <html>. index.html runs the same logic inline before first paint. */
export function applyTheme(choice: ThemeChoice): void {
  const resolved = resolveTheme(choice);
  const root = document.documentElement;
  root.classList.toggle("light", resolved === "light");
  root.classList.toggle("dark", resolved === "dark");
  document
    .querySelector('meta[name="theme-color"]')
    ?.setAttribute("content", resolved === "light" ? "#f4f6fa" : "#020617");
}

const listeners = new Set<(c: ThemeChoice) => void>();

export function setThemeChoice(choice: ThemeChoice): void {
  localStorage.setItem(THEME_KEY, choice);
  applyTheme(choice);
  listeners.forEach((fn) => fn(choice));
}

/** Current choice + setter; stays in sync across components and with the OS setting. */
export function useTheme() {
  const [choice, setChoice] = useState<ThemeChoice>(getThemeChoice);

  useEffect(() => {
    listeners.add(setChoice);
    return () => {
      listeners.delete(setChoice);
    };
  }, []);

  useEffect(() => {
    if (choice !== "system") return;
    const mq = window.matchMedia("(prefers-color-scheme: light)");
    const onChange = () => applyTheme("system");
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [choice]);

  const set = useCallback((c: ThemeChoice) => setThemeChoice(c), []);
  return { choice, resolved: resolveTheme(choice), setTheme: set };
}
