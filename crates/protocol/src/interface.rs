//! What the web interface in `interface/` takes from this crate, written as files it commits:
//! the TypeScript types of the messages with the constants and labels it needs, and the vectors
//! its port of [`check`] and [`check_title`] is tested with.
//!
//! The tests fail when a file is stale. `mise run interface-types` writes them again.

use crate::request::{self, check};
use crate::*;
use serde_json::{Value, json};
use std::path::Path;
use ts_rs::{Config, TS};

/// Writes `contents` to `interface/src/protocol/<name>` with `FRONDE_WRITE_INTERFACE`, else
/// fails when the committed file differs.
fn expect_file(name: &str, contents: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../interface/src/protocol")
        .join(name);
    if std::env::var_os("FRONDE_WRITE_INTERFACE").is_some() {
        std::fs::create_dir_all(path.parent().expect("a file in a directory")).unwrap();
        std::fs::write(&path, contents).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == contents,
        "{} is stale: run `mise run interface-types`",
        path.display()
    );
}

/// A declaration whose optional fields are not also nullable: serde leaves an absent field out,
/// it never sends `null`.
fn without_null(declaration: &str) -> String {
    let mut parts = declaration.split("?: ");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push_str("?: ");
        match part.split_once(" | null,") {
            Some((kind, rest)) if !kind.contains(',') => {
                out.push_str(kind);
                out.push(',');
                out.push_str(rest);
            }
            _ => out.push_str(part),
        }
    }
    out
}

/// The declarations of these types, one variant per line.
macro_rules! declarations {
    ($config:expr, $($type:ty),* $(,)?) => {
        [$(<$type as TS>::decl($config)),*]
            .map(|declaration| {
                let declaration = without_null(&declaration).replace(" | { ", "\n  | { ");
                format!("export {declaration}\n")
            })
            .join("\n")
    };
}

#[test]
fn typescript_types_are_current() {
    // The server's ids stay far below 2^53: plain numbers, as JSON carries them.
    let config = Config::new().with_large_int("number");
    let types = declarations!(
        &config,
        // The conversation.
        ThreadId,
        Attachment,
        FileKind,
        FileEntry,
        FolderListing,
        changes::ChangeKind,
        changes::FileChange,
        changes::TurnChanges,
        changes::ChangeSummary,
        changes::ChangeHistory,
        Entry,
        Event,
        WokenBy,
        ToolState,
        ToolDetail,
        ToolFile,
        TurnOutcome,
        HoldReason,
        ThreadStatus,
        ThreadSummary,
        ProviderChoice,
        ModelChoice,
        ClientMsg,
        Organization,
        ServerMsg,
        // Requests and their answers.
        Card,
        CallBy,
        Field,
        TextFormat,
        ChoiceOption,
        PermissionChoice,
        PermissionKind,
        ToolKind,
        Remember,
        Keep,
        KeyPlace,
        Response,
        FieldValue,
        SecretValue,
        SecretAnswer,
        ChoiceAnswer,
        Outcome,
        // Subscription usage.
        usage::AccountActivity,
        usage::AccountUsage,
        usage::Window,
        usage::WindowKind,
        usage::LimitStatus,
    );
    let constants = [
        ("MAIN_THREAD", ThreadId::MAIN.0.to_string()),
        ("CLOSE_SIGNED_OUT", CLOSE_SIGNED_OUT.to_string()),
        ("MAX_TITLE", MAX_TITLE.to_string()),
        ("MAX_SNOOZE_DAYS", MAX_SNOOZE_DAYS.to_string()),
        ("MAX_ATTACHMENTS", MAX_ATTACHMENTS.to_string()),
        ("MAX_TURN_THOUGHT", MAX_TURN_THOUGHT.to_string()),
        ("INLINE_IMAGE_TYPES", json!(INLINE_IMAGE_TYPES).to_string()),
        ("MAX_VIEWED_SIZE", MAX_VIEWED_SIZE.to_string()),
        ("MAX_TEXT", request::MAX_TEXT.to_string()),
        ("MAX_SECRET", request::MAX_SECRET.to_string()),
        (
            "BROWSER_SETUP_PAGE",
            json!(request::BROWSER_SETUP_PAGE).to_string(),
        ),
        (
            "BROWSER_SETUP_PAGE_WITHOUT_PACKAGE",
            json!(request::BROWSER_SETUP_PAGE_WITHOUT_PACKAGE).to_string(),
        ),
    ]
    .map(|(name, value)| format!("export const {name} = {value};\n"))
    .join("");
    let labels = |name: &str, key: &str, pairs: Vec<(Value, &str)>| {
        let rows: String = pairs
            .into_iter()
            .map(|(value, label)| {
                let value = value.as_str().expect("a unit variant").to_owned();
                format!("  {value}: {},\n", json!(label))
            })
            .collect();
        format!("export const {name}: Record<{key}, string> = {{\n{rows}}};\n")
    };
    let permissions = labels(
        "PERMISSION_LABELS",
        "PermissionKind",
        [
            PermissionKind::AllowOnce,
            PermissionKind::AllowAlways,
            PermissionKind::RejectOnce,
            PermissionKind::RejectAlways,
        ]
        .map(|kind| (json!(kind), kind.label()))
        .into(),
    );
    let tools = labels(
        "TOOL_LABELS",
        "ToolKind",
        [
            ToolKind::Read,
            ToolKind::Edit,
            ToolKind::Delete,
            ToolKind::Move,
            ToolKind::Search,
            ToolKind::Execute,
            ToolKind::Think,
            ToolKind::Fetch,
            ToolKind::SwitchMode,
            ToolKind::Other,
        ]
        .map(|kind| (json!(kind), kind.label()))
        .into(),
    );
    expect_file(
        "generated.ts",
        &format!(
            "// Generated from crates/protocol by `mise run interface-types`. Do not edit.\n\n\
             {types}\n{constants}\n{permissions}\n{tools}"
        ),
    );
}

/// A long run of one character as `{"$repeat": c, "$times": n}`, to keep the vectors readable.
fn shorten(value: &mut Value) {
    match value {
        Value::String(text) => {
            let mut chars = text.chars();
            if let Some(first) = chars.next()
                && text.len() > 100
                && chars.all(|c| c == first)
            {
                *value = json!({"$repeat": first, "$times": text.chars().count()});
            }
        }
        Value::Array(items) => items.iter_mut().for_each(shorten),
        Value::Object(fields) => fields.values_mut().for_each(shorten),
        _ => {}
    }
}

fn form(fields: Vec<Field>) -> Card {
    Card::Form {
        message: String::new(),
        fields,
        submit: None,
        truncated: false,
        replaced: false,
        during: Vec::new(),
        url: None,
        body: None,
    }
}

fn choice(multi: bool, other: bool, required: bool, note: bool) -> Field {
    let option = |label: &str| ChoiceOption {
        label: label.into(),
        description: None,
        preview: None,
        recommended: false,
    };
    Field::Choice {
        key: "q".into(),
        header: None,
        question: "Laquelle ?".into(),
        options: vec![option("Mealie"), option("Seerr")],
        multi,
        other,
        required,
        note,
        default: None,
    }
}

fn text(
    format: Option<TextFormat>,
    min_length: Option<u32>,
    max_length: Option<u32>,
    required: bool,
) -> Field {
    Field::Text {
        key: "q".into(),
        title: "Texte".into(),
        description: None,
        placeholder: None,
        format,
        min_length,
        max_length,
        default: None,
        required,
    }
}

fn number(integer: bool, min: Option<f64>, max: Option<f64>, required: bool) -> Field {
    Field::Number {
        key: "q".into(),
        title: "Nombre".into(),
        description: None,
        integer,
        min,
        max,
        default: None,
        required,
    }
}

fn toggle() -> Field {
    Field::Toggle {
        key: "q".into(),
        title: "Activer".into(),
        description: None,
        default: false,
    }
}

fn secret(required: bool) -> Field {
    Field::Secret {
        key: "q".into(),
        title: "Jeton".into(),
        description: None,
        required,
    }
}

fn picked(selected: &[&str], other: Option<&str>, note: Option<&str>) -> FieldValue {
    ChoiceAnswer {
        selected: selected.iter().map(|s| (*s).to_owned()).collect(),
        other: other.map(str::to_owned),
        note: note.map(str::to_owned),
    }
    .into()
}

fn typed(value: &str) -> FieldValue {
    FieldValue::Text(value.into())
}

fn hidden(value: &str) -> FieldValue {
    FieldValue::Secret(SecretAnswer {
        secret: SecretValue::new(value.into()),
    })
}

/// Every answer worth comparing: each field kind with what it takes and what it refuses.
fn answers() -> Vec<(Card, Response)> {
    let mut cases = Vec::new();
    let mut field = |field: Field, values: Vec<Option<FieldValue>>| {
        for value in values {
            let values = value.map(|value| ("q".to_owned(), value));
            cases.push((
                form(vec![field.clone()]),
                Response::Form {
                    values: values.into_iter().collect(),
                },
            ));
        }
    };
    let long = "x".repeat(request::MAX_TEXT);
    let longer = "x".repeat(request::MAX_TEXT + 1);

    field(
        choice(false, false, true, true),
        vec![
            None,
            Some(picked(&[], None, None)),
            Some(picked(&["Mealie"], None, None)),
            Some(picked(&["Immich"], None, None)),
            Some(picked(&["Mealie", "Seerr"], None, None)),
            Some(picked(&["Mealie"], None, Some("le soir"))),
            Some(picked(&[], Some("Paperless"), None)),
            Some(typed("Mealie")),
            Some(FieldValue::Toggle(true)),
        ],
    );
    field(
        choice(true, true, false, false),
        vec![
            None,
            Some(picked(&["Mealie", "Seerr"], Some("Paperless"), None)),
            Some(picked(&["Mealie", "Mealie"], None, None)),
            Some(picked(&[], Some("  \u{a0} "), None)),
            Some(picked(&[], Some(&longer), None)),
            Some(picked(&[], Some(&long), None)),
            Some(picked(&[], None, Some("sans choix"))),
        ],
    );
    field(
        choice(false, true, false, true),
        vec![
            Some(picked(&["Mealie"], Some("Paperless"), None)),
            Some(picked(&[], None, Some(&longer))),
        ],
    );

    field(
        text(None, None, None, true),
        vec![
            None,
            Some(typed("")),
            Some(typed(" \u{a0}\n ")),
            Some(typed("\u{feff}")),
            Some(typed("a")),
            Some(typed(&long)),
            Some(typed(&longer)),
            Some(FieldValue::Number(1.0)),
            Some(picked(&["Mealie"], None, None)),
        ],
    );
    field(text(None, None, None, false), vec![None, Some(typed(" "))]);
    field(
        text(None, Some(3), Some(5), false),
        vec![
            Some(typed("ab")),
            Some(typed("  ab  ")),
            Some(typed("abc")),
            Some(typed("😀😀😀😀😀")),
            Some(typed("abcdef")),
        ],
    );
    field(
        text(None, None, Some(9000), false),
        vec![Some(typed(&longer))],
    );
    field(
        text(Some(TextFormat::Email), None, None, true),
        [
            "alix@example.org",
            " alix@example.org ",
            "alix@example",
            "@example.org",
            "alix@.org",
            "alix@example.",
            "al ix@example.org",
            "a@b@c.org",
            "alix",
        ]
        .map(|value| Some(typed(value)))
        .into(),
    );
    field(
        text(Some(TextFormat::Uri), None, None, true),
        [
            "https://example.org/page",
            "mailto:alix@example.org",
            "x-y+z.1:rest",
            "https:",
            "1http://example.org",
            "ht_tp://example.org",
            "example.org",
            "https://exa mple.org",
        ]
        .map(|value| Some(typed(value)))
        .into(),
    );
    field(
        text(Some(TextFormat::Date), None, None, true),
        [
            "2026-11-17",
            "2028-02-29",
            "2026-02-29",
            "2026-04-31",
            "2026-13-01",
            "2026-00-10",
            "17/11/2026",
            "2026-11",
            "demain",
        ]
        .map(|value| Some(typed(value)))
        .into(),
    );
    field(
        text(Some(TextFormat::DateTime), None, None, true),
        [
            "2026-11-17T14:30:00+01:00",
            "2026-11-17T14:30:00Z",
            "2026-11-17T14:30:00.5-05:30",
            "2026-11-17T14:30+01:00",
            "2026-11-17T14:30:00",
            "2026-11-17T24:00:00Z",
            "2026-11-17T14:60:00Z",
            "2026-02-30T10:00:00Z",
            "2026-11-17",
        ]
        .map(|value| Some(typed(value)))
        .into(),
    );

    field(
        number(false, None, None, true),
        vec![
            None,
            Some(FieldValue::Number(-3.5)),
            Some(typed("3")),
            Some(FieldValue::Toggle(false)),
        ],
    );
    field(
        number(true, Some(1.0), Some(10.0), false),
        [0.0, 1.0, 2.5, 10.0, 11.0]
            .map(|value| Some(FieldValue::Number(value)))
            .into_iter()
            .chain([None])
            .collect(),
    );
    field(
        number(true, None, None, false),
        [
            9_007_199_254_740_991.0,
            9_007_199_254_740_992.0,
            -9_007_199_254_740_992.0,
        ]
        .map(|value| Some(FieldValue::Number(value)))
        .into(),
    );
    field(
        number(false, Some(2.5), Some(1e21), false),
        [1.0, 2e21]
            .map(|value| Some(FieldValue::Number(value)))
            .into(),
    );
    field(
        number(false, Some(0.000_000_1), None, false),
        vec![Some(FieldValue::Number(0.0))],
    );

    field(
        toggle(),
        vec![
            None,
            Some(FieldValue::Toggle(true)),
            Some(FieldValue::Toggle(false)),
            Some(typed("true")),
            Some(FieldValue::Number(1.0)),
        ],
    );

    let full = "x".repeat(request::MAX_SECRET);
    let over = "é".repeat(request::MAX_SECRET / 2 + 1);
    field(
        secret(true),
        vec![
            None,
            Some(hidden("")),
            Some(hidden(" ")),
            Some(hidden(&full)),
            Some(hidden(&over)),
            Some(typed("jeton")),
        ],
    );
    field(secret(false), vec![None, Some(hidden(""))]);

    // Several fields: an unknown key, and the first field at fault.
    let two = form(vec![
        text(None, None, None, true),
        Field::Toggle {
            key: "t".into(),
            title: "Activer".into(),
            description: None,
            default: false,
        },
    ]);
    for keys in [vec!["q", "zz", "aa"], vec!["t"]] {
        cases.push((
            two.clone(),
            Response::Form {
                values: keys
                    .into_iter()
                    .map(|key| (key.to_owned(), FieldValue::Toggle(true)))
                    .collect(),
            },
        ));
    }

    let permission = Card::Permission {
        title: "Lire l'agenda".into(),
        tool: Some(ToolKind::Read),
        body: None,
        options: vec![PermissionChoice {
            id: "allow-once".into(),
            kind: PermissionKind::AllowOnce,
            label: None,
            detail: None,
        }],
        truncated: false,
        replaced: false,
    };
    let secret_card = |remember: bool| Card::Secret {
        label: "Mot de passe".into(),
        reason: "Pour lire ton agenda.".into(),
        placeholder: None,
        url: None,
        origin: None,
        remember: remember.then(|| Remember {
            name: "agenda".into(),
            origin: "https://example.org".into(),
            replaces: false,
        }),
    };
    let given = |value: &str, keep: Keep| Response::Secret {
        value: SecretValue::new(value.into()),
        keep,
    };
    let allow = |choice: &str| Response::Permission {
        choice: choice.into(),
    };
    let empty = Response::Form {
        values: Default::default(),
    };
    // A proposal: a form without fields, the material to review in its body.
    let proposal = Card::Form {
        message: "skills/monthly-review/SKILL.md".into(),
        fields: Vec::new(),
        submit: Some("Approuver".into()),
        truncated: false,
        replaced: false,
        during: Vec::new(),
        url: None,
        body: Some("+Review the statement\n-Skip it".into()),
    };
    cases.extend([
        (proposal.clone(), empty.clone()),
        (proposal, Response::Decline),
        (permission.clone(), allow("allow-once")),
        (permission.clone(), allow("allow-always")),
        (permission.clone(), empty.clone()),
        (permission.clone(), Response::Decline),
        (form(Vec::new()), empty.clone()),
        (
            Card::Form {
                message: "Saisis le code ABCD-EFGH sur la page de connexion.".into(),
                fields: Vec::new(),
                submit: Some("J'ai saisi le code".into()),
                truncated: false,
                replaced: false,
                during: Vec::new(),
                url: Some("https://example.org/sign-in".into()),
                body: None,
            },
            empty.clone(),
        ),
        (form(Vec::new()), allow("allow-once")),
        (form(vec![secret(true)]), Response::Decline),
        (secret_card(false), given("hunter2", Keep::Conversation)),
        (secret_card(false), given("hunter2", Keep::Day)),
        (secret_card(false), given("hunter2", Keep::Month)),
        (secret_card(false), given("hunter2", Keep::Always)),
        (secret_card(true), given("hunter2", Keep::Month)),
        (secret_card(true), given("hunter2", Keep::Always)),
        (secret_card(true), given("", Keep::Conversation)),
        (secret_card(true), given(" ", Keep::Conversation)),
        (secret_card(true), given(&full, Keep::Conversation)),
        (secret_card(true), given(&over, Keep::Conversation)),
        (secret_card(true), empty),
        (secret_card(true), Response::Decline),
    ]);
    cases
}

/// The titles the interface checks before it renames a thread.
fn titles() -> Vec<String> {
    [
        "Garage",
        "  Garage  ",
        "",
        "   ",
        "a\nb",
        "a\tb",
        "a\u{202e}b",
        "a\u{200b}b",
        "a\u{7}b",
        "a\u{ad}b",
        "a\u{e000}b",
        "a\u{2028}b",
        "Élodie 😀",
    ]
    .map(str::to_owned)
    .into_iter()
    .chain(["x".repeat(MAX_TITLE), "x".repeat(MAX_TITLE + 1)])
    .collect()
}

#[test]
fn check_vectors_are_current() {
    let lines = |values: Vec<Value>| {
        values
            .into_iter()
            .map(|mut value| {
                shorten(&mut value);
                format!("    {value}")
            })
            .collect::<Vec<_>>()
            .join(",\n")
    };
    let answers = answers()
        .into_iter()
        .map(|(card, response)| {
            let invalid = check(&card, &response)
                .err()
                .map(|invalid| json!({"key": invalid.key, "message": invalid.message}));
            json!({"card": card, "response": response, "invalid": invalid})
        })
        .collect();
    let titles = titles()
        .into_iter()
        .map(|title| match check_title(&title) {
            Ok(kept) => json!({"title": title, "kept": kept}),
            Err(why) => json!({"title": title, "error": why}),
        })
        .collect();
    expect_file(
        "vectors.json",
        &format!(
            "{{\n  \"answers\": [\n{}\n  ],\n  \"titles\": [\n{}\n  ]\n}}\n",
            lines(answers),
            lines(titles)
        ),
    );
}
