import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { automatic, preference, type Language, type Preference } from "./model/language";
import { messages } from "./model/messages";

// The node serves one owner. This preference belongs to this browser and origin, not to an
// account, and must never carry any of the node's settings or credentials.
const KEY = "fronde.ui.language";

function read(area?: Storage | null): Preference | undefined {
  try {
    const storage = window.localStorage;
    if (area === undefined || area === storage) return preference(storage.getItem(KEY));
  } catch {
    // An unavailable store says nothing about the current choice.
  }
}

const browserLanguage = () => automatic(navigator.languages.length ? navigator.languages : [navigator.language]);

type Choice = {
  language: Language;
  choice: Preference;
  choose: (value: Preference) => void;
  temporary: boolean;
};

const Context = createContext<Choice>({ language: "fr", choice: "auto", choose: () => {}, temporary: false });

export function useLanguage() {
  const state = useContext(Context);
  return { ...state, t: messages[state.language] };
}

export function LanguageProvider({ children }: { children: ReactNode }) {
  const [choice, setChoice] = useState<Preference>(() => read() ?? "auto");
  const [browser, setBrowser] = useState(browserLanguage);
  const [temporary, setTemporary] = useState(false);
  const language = choice === "auto" ? browser : choice;
  useEffect(() => {
    document.documentElement.lang = language;
  }, [language]);
  useEffect(() => {
    const update = () => setBrowser(browserLanguage());
    window.addEventListener("languagechange", update);
    return () => window.removeEventListener("languagechange", update);
  }, []);
  useEffect(() => {
    if (temporary) return;
    const sync = (area?: Storage | null) => {
      // Another tab's notification can arrive after a newer write, including one in this tab.
      const current = read(area);
      if (current !== undefined) setChoice(current);
    };
    const update = (event: StorageEvent) => {
      if (event.key === KEY || event.key === null) sync(event.storageArea);
    };
    window.addEventListener("storage", update);
    sync();
    return () => window.removeEventListener("storage", update);
  }, [temporary]);

  function choose(value: Preference) {
    setChoice(value);
    try {
      if (value === "auto") localStorage.removeItem(KEY);
      else localStorage.setItem(KEY, value);
      setTemporary(false);
    } catch {
      setTemporary(true);
    }
  }

  return <Context value={{ language, choice, choose, temporary }}>{children}</Context>;
}
