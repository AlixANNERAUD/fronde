import type { Language } from "./language";

// One compact date formatter per language, shared by every row in the tree.
const modified = (language: Language) => new Intl.DateTimeFormat(language, { dateStyle: "short", timeStyle: "short" });

const fr = {
  unreadable: "Impossible de lire le dossier.",
  empty: "Dossier vide.",
  incomplete: "La liste est incomplète.",
  link: "lien",
  special: "fichier spécial",
  modified: modified("fr"),
};

export const folderDisplay = {
  fr,
  en: {
    unreadable: "Couldn’t read the folder.",
    empty: "Empty folder.",
    incomplete: "The list is incomplete.",
    link: "link",
    special: "special file",
    modified: modified("en"),
  },
} satisfies Record<Language, typeof fr>;
