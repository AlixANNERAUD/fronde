//! A small regression set, not a measure of model performance. Exercise the MCP tool handler
//! with a fixed local catalog, including tools with no description and cross-references.
use crate::tools::{Registry, meta_tools, typed_tool};
use serde_json::{Value, json};
use std::sync::Arc;

const CATALOG: &[(&str, &str)] = &[
    (
        "agenda_list_events",
        "List upcoming calendar events for the next seven days.",
    ),
    ("agenda_create_event", "Schedule an event in a calendar."),
    (
        "agenda_delete_event",
        "Delete an event. Use agenda_list_events to find its ID first.",
    ),
    ("agenda_update_event", "Move or edit a calendar event."),
    ("work_list_events", "List calendar events."),
    ("work_create_event", "Create a calendar event."),
    ("post_search_messages", "Find mail by sender or subject."),
    ("post_send_message", "Send an email."),
    (
        "post_delete_message",
        "Delete an email returned by post_search_messages.",
    ),
    ("post_list_folders", "List all my mail folders."),
    ("music_list_playlists", "List saved playlists."),
    ("music_delete_playlist", "Remove a playlist."),
    ("music_add_track", "Add a track to a playlist."),
    ("music_rename_playlist", ""),
    (
        "files_find_receipts",
        "Search scanned receipts by date, store or amount.",
    ),
    ("files_upload_receipt", "Upload a receipt."),
    (
        "files_search_documents",
        "Look up documents by tag, title or text.",
    ),
    ("files_delete_document", "Remove a scanned document."),
    ("ledger_list_transactions", "Show bank transactions."),
    (
        "ledger_update_transaction",
        "Change a transaction's category.",
    ),
    ("ledger_export_invoices", ""),
    ("archive_search_messages", "Search archived messages."),
    (
        "archive_list_files",
        "List all files. Can include exports from work or agenda.",
    ),
];

const TASKS: &[(&str, &str)] = &[
    ("agenda_list_events", "agenda_list_events"),
    ("AGENDA.list-events", "agenda_list_events"),
    ("work calendar events", "work_list_events"),
    ("create an event at work", "work_create_event"),
    ("affiche les événements de mon agenda", "agenda_list_events"),
    ("créer un événement dans agenda", "agenda_create_event"),
    ("déplacer un événement de l'agenda", "agenda_update_event"),
    (
        "supprimer un événement de mon agenda",
        "agenda_delete_event",
    ),
    ("post search messages", "post_search_messages"),
    ("find an email by subject", "post_search_messages"),
    ("envoie un courriel", "post_send_message"),
    ("effacer un mail", "post_delete_message"),
    ("mail folders", "post_list_folders"),
    ("show my playlists", "music_list_playlists"),
    ("voir mes playlsits", "music_list_playlists"),
    ("add a track to a playlist", "music_add_track"),
    ("renommer une playlist", "music_rename_playlist"),
    ("delete playlist", "music_delete_playlist"),
    ("retrouver un justificatif", "files_find_receipts"),
    ("reçus par montant", "files_find_receipts"),
    ("upload receipt", "files_upload_receipt"),
    ("search documnts", "files_search_documents"),
    ("mes opérations bancaires", "ledger_list_transactions"),
    ("modifier une transaction", "ledger_update_transaction"),
    ("exporter les factures", "ledger_export_invoices"),
    ("search archived messages", "archive_search_messages"),
    ("archive files", "archive_list_files"),
];

const MISSING: &[&str] = &[
    "quasar",
    "find a quasar",
    "search exoplanets",
    "crée une fusée",
    "where is my telescope",
    "!!!",
];

fn catalog() -> Arc<Registry> {
    let registry = Arc::new(Registry::new());
    registry.replace_source("hub", meta_tools(&registry, None, None, None));
    for &(name, description) in CATALOG {
        let (mut def, handler) = typed_tool(name, description, true, |_: Value| async {
            panic!("discovery must never execute a tool")
        });
        def.source = name.split_once('_').unwrap().0.into();
        registry.register(def, handler).unwrap();
    }
    registry
}

#[tokio::test]
async fn bilingual_tool_discovery() {
    let registry = catalog();
    let (mut first, mut three, mut rejected) = (0, 0, 0);
    for &(need, expected) in TASKS {
        let found = registry
            .call("search_tools", json!({"need": need, "limit": 3}))
            .await;
        assert!(!found.is_error);
        let names: Vec<_> = found
            .value
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["name"].as_str().unwrap())
            .collect();
        assert!(names.len() <= 3);
        if names.first() == Some(&expected) {
            first += 1;
        } else {
            eprintln!("{need:?} expected {expected}, found {names:?}");
        }
        three += usize::from(names.contains(&expected));
    }
    for need in MISSING {
        let found = registry.call("search_tools", json!({"need": need})).await;
        assert!(!found.is_error);
        if found.value == json!([]) {
            rejected += 1;
        } else {
            eprintln!(
                "{need:?} expected no match, found {}",
                found.value[0]["name"]
            );
        }
    }
    eprintln!(
        "{} tools, {} tasks: {first} top-1, {three} top-3; {rejected}/{} no-match",
        CATALOG.len(),
        TASKS.len(),
        MISSING.len()
    );
    assert_eq!(
        (first, three, rejected),
        (TASKS.len(), TASKS.len(), MISSING.len())
    );
}

#[tokio::test]
async fn exact_names_return_one_schema_and_sources_beat_mentions() {
    let registry = catalog();
    let mut schemas = 0;
    for &(name, _) in CATALOG {
        let found = registry.call("search_tools", json!({"need": name})).await;
        assert_eq!(found.value[0]["name"], name);
        assert!(found.value[0]["input_schema"].is_object());
        schemas += found.value.as_array().unwrap().len();
    }
    let instructions = crate::guide::instructions("test", &registry.all(), None);
    let list = instructions.split_once("## Other tools\n").unwrap().1;
    eprintln!(
        "{} bytes of names; {schemas} returned schemas in {} exact searches",
        list.len(),
        CATALOG.len()
    );
    assert_eq!(schemas, CATALOG.len());
    let by_source = registry.search("work", 2).await;
    assert_eq!(by_source.len(), 2);
    assert!(by_source.iter().all(|d| d.source == "work"));
}

#[tokio::test]
async fn no_match_explains_how_to_refine_without_dumping_tools() {
    let registry = catalog();
    let miss = registry
        .call("search_tools", json!({"need": "find a quasar"}))
        .await;
    assert_eq!(miss.value, json!([]));
    let hint = miss.next.unwrap();
    assert!(hint.contains("exact") && hint.contains("source"));
    assert!(!CATALOG.iter().any(|(name, _)| hint.contains(name)));
    assert!(hint.len() < 200);
}

#[tokio::test]
async fn explicit_source_never_spills_into_a_different_account() {
    let registry = catalog();
    for (need, expected) in [
        ("work", vec!["work_list_events", "work_create_event"]),
        ("agenda: créer un événement", vec!["agenda_create_event"]),
        ("music remove playlist", vec!["music_delete_playlist"]),
        ("work: search messages", vec![]),
        ("post: find exoplanets", vec![]),
    ] {
        let found = registry.search(need, 10).await;
        assert_eq!(
            found.into_iter().map(|d| d.name).collect::<Vec<_>>(),
            expected,
            "{need}"
        );
    }
}

#[tokio::test]
async fn precise_matches_do_not_pad_the_result_with_partial_ones() {
    let registry = catalog();
    let result = registry.search("find an email by subject", 10).await;
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].name, "post_search_messages");
    assert!(registry.search("the", 10).await.is_empty());
}

#[tokio::test]
async fn identifiers_do_not_relax_into_unrelated_tools() {
    let registry = catalog();
    for need in [
        "archive_delete_message",
        "post_delete_messag",
        "lost_search_messages",
        "lost_list_playlsits",
        "unknown: documents",
    ] {
        assert!(registry.search(need, 10).await.is_empty(), "{need}");
    }
    for need in [
        "music_list_playlsits",
        "music: list playlsits",
        "list playlsits",
    ] {
        let found = registry.search(need, 10).await;
        assert_eq!(found.len(), 1, "{need}");
        assert_eq!(found[0].name, "music_list_playlists", "{need}");
    }
    for need in [
        "find receipts: tax",
        "find receipts at 14:30",
        "https://example.invalid/receipts",
    ] {
        let found = registry.search(need, 10).await;
        assert_eq!(found[0].name, "files_find_receipts", "{need}");
    }
}
