import type { Language } from "./language";

const units = { fr: ["o", "Ko", "Mo"], en: ["B", "KiB", "MiB"] } as const;

export function formatSize(bytes: number, language: Language = "fr"): string {
  const [byte, kilo, mega] = units[language];
  if (bytes < 1024) return `${bytes} ${byte}`;
  const [value, unit] = bytes < 1024 ** 2 ? [bytes / 1024, kilo] : [bytes / 1024 ** 2, mega];
  return `${value.toLocaleString(language, { maximumFractionDigits: value < 10 ? 1 : 0 })} ${unit}`;
}
