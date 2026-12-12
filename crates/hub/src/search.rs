//! Full-text index over tool names and descriptions: SQLite FTS5 in memory, through SeaORM.
//! It holds nothing durable, so it stays out of `fronde.db`, and is rebuilt from the registry
//! at the first search after the tools changed.

#[cfg(test)]
mod benchmark;
mod need;

use crate::tools::ToolDef;
use need::Need;
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement,
    TransactionTrait,
};
use std::collections::BTreeSet;
use tokio::sync::Mutex;

/// Turn free text into a safe FTS5 query: every word quoted, prefix-matched, OR-joined.
pub fn fts_query(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect();
    (!words.is_empty()).then(|| words.join(" OR "))
}

#[derive(Default)]
pub struct ToolIndex {
    /// Created at the first search; `None` again after an error, so the next search starts over.
    built: Mutex<Option<Built>>,
}

struct Built {
    db: DatabaseConnection,
    /// The registry generation the table holds.
    generation: u64,
    vocabulary: BTreeSet<String>,
    sources: BTreeSet<String>,
}

/// One in-memory database. Each SQLite connection to `:memory:` has its own database, so the
/// pool keeps exactly one connection and never closes it for being idle or old.
async fn connect() -> Result<DatabaseConnection, sea_orm::DbErr> {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .sqlx_logging(false);
    Database::connect(options).await
}

async fn rebuild(db: &DatabaseConnection, tools: &[ToolDef]) -> Result<(), sea_orm::DbErr> {
    let tx = db.begin().await?;
    tx.execute_unprepared(
        "CREATE VIRTUAL TABLE IF NOT EXISTS t USING fts5(name, description, source, intent UNINDEXED, \
         tokenize='unicode61 remove_diacritics 2')",
    )
    .await?;
    tx.execute_unprepared("DELETE FROM t").await?;
    for def in tools {
        tx.execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO t(name, description, source, intent) VALUES (?, ?, ?, ?)",
            [
                def.name.as_str().into(),
                def.description.as_str().into(),
                def.source.as_str().into(),
                need::tool_intent(def).into(),
            ],
        ))
        .await?;
    }
    tx.commit().await
}

async fn query(
    db: &DatabaseConnection,
    need: &Need,
    strict: bool,
    limit: usize,
) -> Result<Vec<String>, sea_orm::DbErr> {
    // Explicit identifiers win. Otherwise use the requested action, then prefer hits in
    // names and sources over descriptions, with stable ties even after a source reconnects.
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT name FROM t WHERE t MATCH ?1
             AND (?5 = '' OR source = ?5)
             AND (NOT ?6 OR name = ?2 OR source = ?2)
             AND (name = ?2 OR source = ?2 OR ?3 = '' OR intent = '' OR intent = ?3)
             ORDER BY name = ?2 DESC, source = ?2 DESC,
                CASE WHEN ?3 = '' THEN intent IN ('read', '') ELSE intent = ?3 END DESC,
                (?4 != '' AND instr('_' || name || '_', '_' || ?4 || '_') > 0) DESC,
                bm25(t, 6, 1, 3), length(name), name LIMIT ?7",
            [
                need.query(strict).into(),
                need.name.as_str().into(),
                need.intent.into(),
                need.verb.into(),
                need.source.as_str().into(),
                need.literal.into(),
                (limit as i64).into(),
            ],
        ))
        .await?;
    let mut names: Vec<String> = rows
        .iter()
        .map(|r| r.try_get_by_index(0))
        .collect::<Result<_, _>>()?;
    // The agent already knows the name. Don't spend context on adjacent schemas.
    if names.first() == Some(&need.name) {
        names.truncate(1);
    }
    Ok(names)
}

impl ToolIndex {
    /// Names of the tools matching `query_text`, best first. `generation` names the registry's
    /// current tools: when the index holds another, `tools` lists them and the index is rebuilt.
    pub async fn search(
        &self,
        generation: u64,
        tools: impl FnOnce() -> Vec<ToolDef>,
        query_text: &str,
        limit: usize,
    ) -> Vec<String> {
        if limit == 0 || !query_text.chars().take(512).any(char::is_alphanumeric) {
            return Vec::new();
        }
        let mut built = self.built.lock().await;
        let result = async {
            if built.as_ref().is_none_or(|b| b.generation != generation) {
                let db = match built.take() {
                    Some(b) => b.db,
                    None => connect().await?,
                };
                let tools = tools();
                rebuild(&db, &tools).await?;
                let vocabulary = need::vocabulary(&tools);
                *built = Some(Built {
                    db,
                    generation,
                    vocabulary,
                    sources: tools.into_iter().map(|def| def.source).collect(),
                });
            }
            let index = built.as_ref().expect("built above");
            let Some(mut need) = Need::parse(query_text, &index.sources) else {
                return Ok(Vec::new());
            };
            let found = query(&index.db, &need, true, limit).await?;
            if found.is_empty() && need.relax(&index.vocabulary) {
                return query(&index.db, &need, false, limit).await;
            }
            Ok(found)
        }
        .await;
        result.unwrap_or_else(|e| {
            tracing::warn!("tool search: {e}");
            *built = None;
            Vec::new()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{Registry, ToolDef, ToolOutput, meta_tools, typed_tool};
    use serde_json::json;
    use std::sync::Arc;

    fn def(name: &str, description: &str) -> ToolDef {
        ToolDef {
            name: name.into(),
            description: description.into(),
            input_schema: json!({"type": "object"}),
            deferred: true,
            source: "mcphub".into(),
        }
    }

    #[tokio::test]
    async fn finds_by_description_words() {
        let i = ToolIndex::default();
        let ha = def("mcphub_ha_turn_on", "Turn on a light or switch");
        let mealie = def("mcphub_mealie_add_item", "Add an item to the shopping list");
        let both = vec![ha, mealie.clone()];
        assert_eq!(
            i.search(1, || both, "shopping list", 5).await[0],
            "mcphub_mealie_add_item"
        );
        // Same generation: the index is not rebuilt.
        assert_eq!(
            i.search(1, || unreachable!(), "turn on", 5).await[0],
            "mcphub_ha_turn_on"
        );
        // The light tool is gone in the next generation.
        assert!(i.search(2, || vec![mealie], "light", 5).await.is_empty());
    }

    #[test]
    fn fts_query_quotes_every_word() {
        assert_eq!(fts_query("a\"b").as_deref(), Some("\"a\"* OR \"b\"*"));
        assert_eq!(
            fts_query("NEAR(a b)").as_deref(),
            Some("\"NEAR\"* OR \"a\"* OR \"b\"*")
        );
        assert_eq!(fts_query("a*").as_deref(), Some("\"a\"*"));
        assert_eq!(fts_query("(a").as_deref(), Some("\"a\"*"));
        assert_eq!(fts_query("name:a").as_deref(), Some("\"name\"* OR \"a\"*"));
        assert_eq!(
            fts_query("a AND -b").as_deref(),
            Some("\"a\"* OR \"AND\"* OR \"b\"*")
        );
        for q in ["", "*", "(", ":", "\"", "-:*(\""] {
            assert_eq!(fts_query(q), None, "{q:?} has no word");
        }
    }

    #[tokio::test]
    async fn search_survives_fts_syntax() {
        let i = ToolIndex::default();
        // The leading "name:" case now explicitly selects the source named "name".
        let tools = || {
            vec![ToolDef {
                source: "name".into(),
                ..def("a_b", "Something")
            }]
        };
        // A query error gives no hits, so each hostile query also carries a real word: finding
        // the tool proves the query reached FTS5 as valid syntax.
        for q in [
            "\"-:*( AND",
            "",
            "NEAR(",
            "a\"b",
            "*",
            "OR OR",
            "name:",
            "field name:",
            "(",
            "\"",
        ] {
            assert_eq!(
                i.search(1, tools, &format!("{q} something"), 5).await,
                vec!["a_b"],
                "query {q:?}"
            );
        }
    }

    #[tokio::test]
    async fn search_ignores_accents() {
        let i = ToolIndex::default();
        let tools = || vec![def("mcphub_courses", "Liste des courses")];
        assert_eq!(
            i.search(1, tools, "liste courses", 5).await,
            vec!["mcphub_courses"]
        );
        assert_eq!(i.search(1, tools, "lìste", 5).await, vec!["mcphub_courses"]);
    }

    #[tokio::test]
    async fn literal_identifiers_and_specific_read_verbs_win() {
        let index = ToolIndex::default();
        let tools = || {
            vec![
                def("docs_get_tasks", ""),
                def("docs_list_tasks", ""),
                def("docs_search_tasks", ""),
                def("docs__get_tasks", ""),
                def("docs_delete_tasks", "Use docs_list_tasks before deleting."),
            ]
        };
        for (need, expected) in [
            ("docs__get_tasks", "docs__get_tasks"),
            ("DOCS.LIST-TASKS", "docs_list_tasks"),
            ("list tasks", "docs_list_tasks"),
            ("cherche les tasks", "docs_search_tasks"),
            ("get tasks", "docs_get_tasks"),
        ] {
            let hits = index.search(1, tools, need, 5).await;
            assert_eq!(hits.first().map(String::as_str), Some(expected), "{need}");
            assert!(hits.iter().all(|name| !name.contains("delete")), "{need}");
        }
    }

    #[tokio::test]
    async fn an_exact_name_beats_an_identical_source_name() {
        let index = ToolIndex::default();
        let tools = || {
            let mut other = def("docs_list_tasks", "");
            other.source = "docs_list".into();
            vec![def("docs_list", ""), other]
        };
        assert_eq!(index.search(1, tools, "docs_list", 5).await, ["docs_list"]);
    }

    #[tokio::test]
    async fn a_list_in_a_tool_name_can_be_the_object_of_a_mutation() {
        let index = ToolIndex::default();
        let tools = || vec![def("shopping_list_clear", "Clear the shopping list.")];
        assert!(
            index
                .search(1, tools, "show shopping list", 5)
                .await
                .is_empty()
        );
        assert_eq!(
            index.search(1, tools, "clear shopping list", 5).await,
            ["shopping_list_clear"]
        );
    }

    #[tokio::test]
    async fn a_typo_does_not_invent_a_mutation() {
        let index = ToolIndex::default();
        let tools = || vec![def("music_delete_playlist", "Remove a playlist.")];
        for need in [
            "dlete",
            "delte",
            "plzy",
            "playlsit",
            "find playlist",
            "voir playlsit",
        ] {
            assert!(index.search(1, tools, need, 5).await.is_empty(), "{need}");
        }
        assert_eq!(
            index.search(1, tools, "delete playlist", 5).await,
            ["music_delete_playlist"]
        );
    }

    #[tokio::test]
    async fn correction_is_unambiguous_and_follows_registry_changes() {
        let index = ToolIndex::default();
        let farms = def("x_read_farms", "");
        let forms = def("y_read_forms", "");
        assert!(
            index
                .search(1, || vec![farms, forms.clone()], "firms", 5)
                .await
                .is_empty()
        );
        assert_eq!(
            index.search(2, || vec![forms], "firms", 5).await,
            ["y_read_forms"]
        );
        assert!(index.search(3, Vec::new, "firms", 5).await.is_empty());
    }

    #[tokio::test]
    async fn bounded_queries_preserve_a_real_prefix() {
        let index = ToolIndex::default();
        let query = format!("profile {}", "x ".repeat(20_000));
        assert_eq!(
            index
                .search(1, || vec![def("get_profile", "")], &query, 1)
                .await,
            ["get_profile"]
        );
    }

    fn registry_with_echo() -> Arc<Registry> {
        let r = Arc::new(Registry::new());
        r.replace_source("hub", meta_tools(&r, None, None, None));
        let (mut d, h) = typed_tool(
            "mcphub_echo",
            "Echo text back to the caller",
            true,
            |v: serde_json::Value| async move { ToolOutput::ok(v) },
        );
        d.source = "mcphub".into();
        r.register(d, h).unwrap();
        let (d, h) = typed_tool(
            "memory_like",
            "Echo text but visible",
            false,
            |v: serde_json::Value| async move { ToolOutput::ok(v) },
        );
        r.register(d, h).unwrap();
        r
    }

    #[tokio::test]
    async fn search_tools_returns_only_deferred() {
        let r = registry_with_echo();
        let out = r.call("search_tools", json!({"need": "echo text"})).await;
        assert!(!out.is_error, "{}", out.to_text());
        let names: Vec<_> = out
            .value
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(names, vec!["mcphub_echo"]);
        assert!(out.value[0]["input_schema"].is_object());
        assert!(out.next.unwrap().contains("use_tool"));
        let none = r.call("search_tools", json!({"need": "zzzz"})).await;
        assert_eq!(none.value, json!([]));
        assert!(none.next.unwrap().contains("Rephrase"));
    }

    /// An outside client calling.
    fn outside() -> crate::tools::CallContext {
        crate::tools::CallContext {
            caller: fronde_requests::Caller::Mcp("claude-code".into()),
            topic: "conversation".into(),
            turn: None,
            cancelled: tokio_util::sync::CancellationToken::new(),
        }
    }

    #[tokio::test]
    async fn use_tool_calls_deferred() {
        let r = registry_with_echo();
        let out = r
            .call_as(
                &outside(),
                "use_tool",
                json!({"name": "mcphub_echo", "arguments": {"x": 1}}),
            )
            .await;
        assert_eq!(out.value, json!({"x": 1}));
        let missing = r
            .call_as(
                &outside(),
                "use_tool",
                json!({"name": "nope", "arguments": {}}),
            )
            .await;
        assert!(missing.is_error);
    }

    /// `use_tool` forwards only through the gate: without knowing who calls, it calls nothing.
    #[tokio::test]
    async fn use_tool_needs_to_know_who_calls() {
        let r = registry_with_echo();
        let out = r
            .call(
                "use_tool",
                json!({"name": "mcphub_echo", "arguments": {"x": 1}}),
            )
            .await;
        assert!(out.is_error);
        assert!(
            out.to_text().contains("needs to know who calls"),
            "{}",
            out.to_text()
        );
    }

    #[test]
    fn meta_tools_are_visible() {
        let r = registry_with_echo();
        let names: Vec<_> = r.visible().into_iter().map(|d| d.name).collect();
        assert!(
            names.contains(&"search_tools".to_string()) && names.contains(&"use_tool".to_string())
        );
    }
}
