//! Query preparation for deferred tools only. Identifiers are ASCII. Fold accents in the
//! question so the small set of French aliases behaves like the index's unicode61 tokenizer.
use crate::config::is_valid_name;
use crate::tools::ToolDef;
use std::collections::BTreeSet;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub(super) struct Need {
    pub name: String,
    pub source: String,
    pub literal: bool,
    pub intent: &'static str,
    pub verb: &'static str,
    terms: Vec<String>,
}

/// Actions are ranking hints, not permission checks. Don't count verbs mentioned later in
/// descriptions: "Delete an event. Use list_events first" is not a lookup.
fn action(word: &str) -> Option<(&'static str, &'static str)> {
    Some(match word {
        "search" | "find" | "lookup" | "cherche" | "chercher" | "recherche" | "rechercher"
        | "trouve" | "trouver" | "retrouve" | "retrouver" => ("read", "search"),
        "list" | "liste" | "lister" => ("read", "list"),
        "get" | "read" | "show" | "view" | "fetch" | "voir" | "lire" | "affiche" | "afficher"
        | "montre" | "montrer" | "recupere" | "recuperer" => ("read", "get"),
        "create" | "cree" | "creer" => ("create", "create"),
        "add" | "ajoute" | "ajouter" => ("create", "add"),
        "update" | "edit" | "set" | "patch" | "change" | "modifie" | "modifier" => {
            ("update", "update")
        }
        "rename" | "renomme" | "renommer" => ("update", "rename"),
        "move" | "deplace" | "deplacer" => ("update", "move"),
        "delete" | "remove" | "destroy" | "erase" | "supprime" | "supprimer" | "efface"
        | "effacer" | "retire" | "retirer" => ("delete", "delete"),
        "clear" | "empty" | "vide" | "vider" => ("clear", "clear"),
        "cancel" | "annule" | "annuler" => ("cancel", "cancel"),
        "send" | "envoie" | "envoyer" => ("send", "send"),
        "upload" | "televerse" | "televerser" => ("upload", "upload"),
        "export" | "exporte" | "exporter" => ("export", "export"),
        _ => return None,
    })
}

fn fold(text: &str, max_chars: usize) -> String {
    text.chars()
        .take(max_chars)
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .nfc()
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn tool_intent(def: &ToolDef) -> &'static str {
    let name = def
        .name
        .strip_prefix(&def.source)
        .and_then(|tail| tail.strip_prefix('_'))
        .unwrap_or(&def.name);
    // In a name such as shopping_list_clear, "list" is the object, not the action.
    name.split('_')
        .filter_map(action)
        .min_by_key(|(kind, _)| *kind == "read")
        .or_else(|| action(&fold(def.description.split_whitespace().next()?, 32)))
        .map_or("", |(intent, _)| intent)
}

/// Collect identifier words once per generation. Disable correction rather than pick an
/// arbitrary subset of a very large catalog, which might hide a second plausible spelling.
pub(super) fn vocabulary(tools: &[ToolDef]) -> BTreeSet<String> {
    let mut words = BTreeSet::new();
    for term in tools
        .iter()
        .flat_map(|def| def.name.split('_').chain(def.source.split('_')))
    {
        if (4..=25).contains(&term.len()) && action(term).is_none() {
            words.insert(term.to_owned());
            if words.len() > 2048 {
                return BTreeSet::new();
            }
        }
    }
    words
}

// Prefixes cover singulars and plurals. Keep unrecognized terms as they are.
fn aliases(word: &str) -> &str {
    match word.strip_suffix('s').unwrap_or(word) {
        "calendar" | "calendrier" => "calendar calendrier",
        "event" | "evenement" => "event evenement",
        "meeting" | "reunion" => "meeting reunion",
        "reminder" | "rappel" => "reminder rappel",
        "receipt" | "justificatif" | "recu" => "receipt justificatif recu",
        "invoice" | "facture" => "invoice facture",
        "bank" | "bancaire" => "bank bancaire",
        "transaction" | "operation" => "transaction operation",
        "mail" | "email" | "courriel" => "mail email courriel",
        "file" | "fichier" => "file fichier",
        "folder" | "dossier" => "folder dossier",
        "track" | "song" | "morceau" | "chanson" => "track song morceau chanson",
        _ => word,
    }
}

impl Need {
    pub fn parse(text: &str, sources: &BTreeSet<String>) -> Option<Self> {
        // The MCP input is free text. Bound both normalization and FTS expression size.
        const STOP: &[&str] = &[
            "a", "an", "the", "my", "is", "to", "in", "at", "by", "of", "for", "please", "l", "d",
            "le", "la", "les", "un", "une", "des", "mon", "ma", "mes", "de", "du", "dans", "par",
            "sur", "pour",
        ];
        let text = fold(text, 512);
        let text = text.trim();
        let words = |s: &str| {
            s.split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .take(32)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let mut terms = words(text);
        if terms.is_empty() {
            return None;
        }
        // Literal underscores are significant: a server can expose both get_x and get__x.
        let name = if text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            text.to_owned()
        } else {
            terms.join("_")
        };
        // A single valid identifier before a colon is a scope, even after disconnection.
        // Punctuation inside a sentence (or a URL) is ordinary text, not a scope.
        let literal = is_valid_name(text) && (text.contains('_') || sources.contains(text));
        let mut source = String::new();
        if let Some((prefix, rest)) = text.split_once(':')
            && is_valid_name(prefix.trim_end())
            && !rest.starts_with("//")
        {
            source = sources.get(prefix.trim_end())?.clone();
            terms = words(rest);
        } else if let Some((prefix, rest)) = text.split_once(char::is_whitespace)
            && sources.contains(prefix)
            && rest.split_whitespace().next().and_then(action).is_some()
        {
            source = prefix.to_owned();
            terms = words(rest);
        }
        terms.retain(|w| !STOP.contains(&w.as_str()));
        let (intent, verb) = terms.first().and_then(|w| action(w)).unwrap_or_default();
        if !intent.is_empty() {
            // "Find a quasar" must not match every search tool just for the verb.
            if terms.len() > 1 {
                terms.remove(0);
            } else if terms[0] != verb {
                terms.push(verb.into());
            }
        }
        Some(Self {
            name,
            source,
            literal,
            intent,
            verb,
            terms,
        })
    }

    pub fn query(&self, strict: bool) -> String {
        if self.literal || self.terms.is_empty() {
            // A stop word can still be an identifier, but "de" must not expand to delete.
            return format!("{{name source}} : \"{}\"", self.name);
        }
        self.terms
            .iter()
            .map(|term| {
                let quoted = super::fts_query(aliases(term)).expect("nonempty terms");
                format!("({quoted})")
            })
            .collect::<Vec<_>>()
            .join(if strict { " AND " } else { " OR " })
    }

    /// After a miss allow partial topic matches, or correct one unambiguous, reasonably long
    /// identifier word. Never guess a mutation verb or correct an explicit mutation request.
    pub fn relax(&mut self, vocabulary: &BTreeSet<String>) -> bool {
        if self.literal {
            // An identifier is not a bag of words. Only correct the final object of a read
            // operation and require the very same source and verb, including source underscores.
            if let Some((prefix, word)) = self.name.rsplit_once('_')
                && let Some((source, verb)) = prefix.rsplit_once('_')
                && matches!(action(verb), Some(("read", _)))
                && let Some(term) = correction(word, vocabulary)
            {
                self.source = source.to_owned();
                self.name = format!("{prefix}_{term}");
                return is_valid_name(&self.name);
            }
            return false;
        }
        if self.terms.len() > 1 {
            return true;
        }
        if let [word] = self.terms.as_mut_slice()
            && matches!(self.intent, "" | "read")
            && let Some(term) = correction(word, vocabulary)
        {
            *word = term.to_owned();
            self.intent = "read";
            return true;
        }
        false
    }
}

fn correction<'a>(word: &str, vocabulary: &'a BTreeSet<String>) -> Option<&'a str> {
    if !word.is_ascii() || !(5..=24).contains(&word.len()) || vocabulary.contains(word) {
        return None;
    }
    let mut close = vocabulary.iter().filter(|term| {
        term.len().abs_diff(word.len()) <= 1 && strsim::osa_distance(term, word) == 1
    });
    let candidate = close.next()?;
    close.next().is_none().then_some(candidate)
}
