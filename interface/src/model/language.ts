export type Language = "fr" | "en";
export type Preference = Language | "auto";

export function preference(value: string | null): Preference {
  return value === "fr" || value === "en" ? value : "auto";
}

/** First supported language in the browser's order, regardless of region. */
export function automatic(languages: readonly string[]): Language {
  for (const tag of languages) {
    const language = tag.split("-")[0]?.toLowerCase();
    if (language === "fr" || language === "en") return language;
  }
  return "fr";
}

export function dateTime(iso: string, language: Language): string {
  return new Intl.DateTimeFormat(language, { dateStyle: "medium", timeStyle: "short" }).format(new Date(iso));
}
