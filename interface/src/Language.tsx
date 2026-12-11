import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { automatic, preference, type Language, type Preference } from "./model/language";
import { messages } from "./model/messages";

// The node serves one owner. This preference belongs to this browser and origin, not to an
// account, and must never carry any of the node's settings or credentials.
const KEY = "fronde.ui.language";

function read(): Preference {
  try {
    return preference(localStorage.getItem(KEY));
  } catch {
    return "auto";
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
  const [choice, setChoice] = useState(read);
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
