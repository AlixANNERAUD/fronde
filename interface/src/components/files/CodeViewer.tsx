// A text or code file in CodeMirror: line numbers, search (Ctrl+F) and the colours of its
// language. The page loads this module, and each language, only when a file needs it.
// Read-only: editing would add history and the editing keys when `readOnly` is false.

import { standardKeymap } from "@codemirror/commands";
import { LanguageDescription, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, highlightSpecialChars, keymap, lineNumbers } from "@codemirror/view";
import { classHighlighter } from "@lezer/highlight";
import { useLayoutEffect, useRef, type RefObject } from "react";

// The search panel's own words.
const FRENCH = EditorState.phrases.of({
  Find: "Rechercher",
  next: "suivant",
  previous: "précédent",
  all: "tout",
  "match case": "respecter la casse",
  regexp: "expression régulière",
  "by word": "mot entier",
  close: "fermer",
  "current match": "occurrence actuelle",
  "on line": "à la ligne",
});

type Props = { text: string; name: string; readOnly?: boolean; focusFrom: RefObject<HTMLElement | null> };

export default function CodeViewer({ text, name, readOnly = true, focusFrom }: Props) {
  const host = useRef<HTMLDivElement>(null);
  // An inactive tab suspends effects. Rebuild its editor from the same document, search and place.
  const saved = useRef<{
    text: string;
    name: string;
    readOnly: boolean;
    language: Compartment;
    state: EditorState;
    scroll?: ReturnType<EditorView["scrollSnapshot"]>;
  }>(undefined);
  useLayoutEffect(() => {
    if (!host.current) return;
    const previous = saved.current;
    saved.current = undefined;
    const same = previous?.text === text && previous.name === name && previous.readOnly === readOnly ? previous : undefined;
    const language = same?.language ?? new Compartment();
    const view = new EditorView({
      parent: host.current,
      scrollTo: same?.scroll,
      state: same?.state ?? EditorState.create({
        doc: text,
        extensions: [
          lineNumbers(),
          // Shows control characters, those that reorder text included.
          highlightSpecialChars(),
          highlightSelectionMatches(),
          search({ top: true }),
          keymap.of([...searchKeymap, ...standardKeymap]),
          syntaxHighlighting(classHighlighter),
          EditorView.lineWrapping,
          FRENCH,
          readOnly
            ? [
                EditorState.readOnly.of(true),
                // No caret and no keyboard on a phone; still focusable, for the keys.
                EditorView.editable.of(false),
                EditorView.contentAttributes.of({ tabindex: "0", "aria-label": name }),
              ]
            : [],
          language.of([]),
        ],
      }),
    });
    let shown = true;
    LanguageDescription.matchFilename(languages, name)
      ?.load()
      .then(
        (support) => {
          if (shown) view.dispatch({ effects: language.reconfigure(support) });
        },
        // No network, or a newer build replaced the file: the text stays plain.
        () => {},
      );
    // Loading the source can outlast the reader’s decision to resume writing.
    if (focusFrom.current === document.activeElement) view.focus();
    return () => {
      shown = false;
      const { scrollTop, scrollLeft } = view.scrollDOM;
      saved.current = {
        text, name, readOnly,
        state: view.state,
        scroll: scrollTop || scrollLeft ? view.scrollSnapshot() : undefined,
        language,
      };
      view.destroy();
    };
  }, [text, name, readOnly, focusFrom]);
  return <div ref={host} className="file-code h-full min-h-0" />;
}
