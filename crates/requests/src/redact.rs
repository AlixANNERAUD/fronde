//! What keeps the secrets that Fronde holds out of a card. A card is stored and sent to the
//! page, and its texts come from whoever asks: an agent, an MCP client or an upstream server.
//! [`Requests::ask`](crate::Requests::ask) removes the secrets from every card.
//!
//! A text that is only shown loses the secret. A text that cannot change, such as an address or
//! what an approval saves, refuses the card.

use fronde_protocol::{CallBy, Card, Field, FieldValue, Response};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt;

/// Replaces the secrets that Fronde holds in a text. The identity when it holds none.
pub type Redactor = Box<dyn Fn(&str) -> String + Send + Sync>;

/// A request refused because of a secret that Fronde holds: why, and what to do, for the asker.
#[derive(Debug)]
pub struct HeldSecret(pub(crate) String);

impl HeldSecret {
    /// The refusal of a card whose `what` holds a secret.
    fn card(what: &str) -> Self {
        Self(format!(
            "the card was not shown: {what} holds a secret that the user keeps; ask again \
             without the secret"
        ))
    }
}

impl fmt::Display for HeldSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HeldSecret {}

/// The option labels that a card shows changed. An answer names an option by its label, and the
/// asker knows its own only.
#[derive(Default)]
pub(crate) struct Labels(Vec<Label>);

/// The asker's own labels hold the secrets: never printed.
impl fmt::Debug for Labels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Labels").field(&self.0.len()).finish()
    }
}

struct Label {
    key: String,
    shown: String,
    own: String,
}

impl Labels {
    /// Gives each selected option the asker's own label again.
    pub(crate) fn restore(&self, response: &mut Response) {
        let Response::Form { values } = response else {
            return;
        };
        for (key, value) in values {
            let FieldValue::Choice(answer) = value else {
                continue;
            };
            for selected in &mut answer.selected {
                let label = self
                    .0
                    .iter()
                    .find(|label| label.key == *key && label.shown == *selected);
                if let Some(label) = label {
                    selected.clone_from(&label.own);
                }
            }
        }
    }
}

/// Whether a text or a key of `value` holds a secret.
pub(crate) fn holds(value: &Value, redact: &dyn Fn(&str) -> String) -> bool {
    match value {
        Value::String(text) => redact(text) != *text,
        Value::Array(items) => items.iter().any(|item| holds(item, redact)),
        Value::Object(entries) => entries
            .iter()
            .any(|(key, item)| redact(key) != *key || holds(item, redact)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

/// `card` as it may be stored and shown.
pub(crate) fn card(
    card: &Card,
    redact: &dyn Fn(&str) -> String,
) -> Result<(Card, Labels), HeldSecret> {
    let mut card = card.clone();
    let mut labels = Labels::default();
    let clean = |text: &mut String| *text = redact(text);
    let unchanged = |text: &str, what: &str| {
        if redact(text) == text {
            Ok(())
        } else {
            Err(HeldSecret::card(what))
        }
    };
    match &mut card {
        Card::Permission {
            title,
            body,
            options,
            ..
        } => {
            clean(title);
            body.iter_mut().for_each(clean);
            for option in options {
                unchanged(&option.id, "the identifier of an option")?;
                option.label.iter_mut().for_each(clean);
                option.detail.iter_mut().for_each(clean);
            }
        }
        Card::Form {
            message,
            body,
            fields,
            submit,
            during,
            url,
            ..
        } => {
            if let Some(url) = url {
                unchanged(url, "the address of its page")?;
            }
            clean(message);
            body.iter_mut().for_each(clean);
            submit.iter_mut().for_each(clean);
            for call in during {
                if let CallBy::Client { name } = call {
                    clean(name);
                }
            }
            for field in fields {
                unchanged(field.key(), "the name of a field")?;
                clean_field(field, redact, &mut labels)?;
            }
        }
        Card::Secret {
            label,
            reason,
            placeholder,
            url,
            origin,
            remember,
        } => {
            // The secret is bound to and kept under these.
            if let Some(url) = url {
                unchanged(url, "url")?;
            }
            if let Some(origin) = origin {
                unchanged(origin, "origin")?;
            }
            if let Some(remember) = remember {
                unchanged(&remember.name, "remember.name")?;
                unchanged(&remember.origin, "remember.origin")?;
            }
            clean(label);
            clean(reason);
            placeholder.iter_mut().for_each(clean);
        }
    }
    Ok((card, labels))
}

fn clean_field(
    field: &mut Field,
    redact: &dyn Fn(&str) -> String,
    labels: &mut Labels,
) -> Result<(), HeldSecret> {
    let clean = |text: &mut String| *text = redact(text);
    match field {
        Field::Choice {
            key,
            header,
            question,
            options,
            default,
            ..
        } => {
            header.iter_mut().for_each(clean);
            clean(question);
            let before = labels.0.len();
            for option in options.iter_mut() {
                let shown = redact(&option.label);
                if shown != option.label {
                    let own = std::mem::replace(&mut option.label, shown.clone());
                    let key = key.clone();
                    labels.0.push(Label { key, shown, own });
                }
                option.description.iter_mut().for_each(clean);
                option.preview.iter_mut().for_each(clean);
            }
            // The answer names an option by its label.
            let mut seen = HashSet::new();
            if labels.0.len() > before && !options.iter().all(|option| seen.insert(&option.label)) {
                return Err(HeldSecret(
                    "the card was not shown: two options read the same once the secret that the \
                     user keeps is removed; give each option a label without the secret"
                        .into(),
                ));
            }
            // It names an option by its label too.
            default.iter_mut().for_each(clean);
        }
        Field::Text {
            title,
            description,
            placeholder,
            default,
            ..
        } => {
            clean(title);
            description.iter_mut().for_each(clean);
            placeholder.iter_mut().for_each(clean);
            // The user would send it back changed: better empty.
            if default.as_ref().is_some_and(|text| redact(text) != *text) {
                *default = None;
            }
        }
        Field::Number {
            title, description, ..
        }
        | Field::Toggle {
            title, description, ..
        }
        | Field::Secret {
            title, description, ..
        } => {
            clean(title);
            description.iter_mut().for_each(clean);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fronde_protocol::{ChoiceAnswer, ChoiceOption, PermissionChoice, PermissionKind, Remember};
    use serde_json::json;

    const SECRET: &str = "canary-value";

    fn redact(text: &str) -> String {
        text.replace(SECRET, "<secret>")
    }

    fn shown(from: Value) -> (Result<(Card, Labels), HeldSecret>, Card) {
        let asked: Card = serde_json::from_value(from).expect("a card");
        (card(&asked, &redact), asked)
    }

    #[test]
    fn every_shown_text_of_a_card_loses_the_secret() {
        let option = ChoiceOption {
            label: format!("Avec {SECRET}"),
            description: Some(SECRET.into()),
            preview: Some(SECRET.into()),
            recommended: false,
        };
        let form = Card::Form {
            message: SECRET.into(),
            body: Some(SECRET.into()),
            fields: vec![
                Field::Choice {
                    key: "a".into(),
                    header: Some(SECRET.into()),
                    question: SECRET.into(),
                    options: vec![option],
                    multi: false,
                    other: false,
                    required: true,
                    note: false,
                    default: Some(format!("Avec {SECRET}")),
                },
                Field::Text {
                    key: "b".into(),
                    title: SECRET.into(),
                    description: Some(SECRET.into()),
                    placeholder: Some(SECRET.into()),
                    format: None,
                    min_length: None,
                    max_length: None,
                    default: Some(SECRET.into()),
                    required: false,
                },
                Field::Toggle {
                    key: "c".into(),
                    title: SECRET.into(),
                    description: Some(SECRET.into()),
                    default: false,
                },
            ],
            submit: Some(SECRET.into()),
            truncated: false,
            replaced: false,
            during: vec![CallBy::Client {
                name: SECRET.into(),
            }],
            url: None,
        };
        let permission = Card::Permission {
            title: SECRET.into(),
            tool: None,
            body: Some(SECRET.into()),
            options: vec![PermissionChoice {
                id: "allow".into(),
                kind: PermissionKind::AllowOnce,
                label: Some(SECRET.into()),
                detail: Some(SECRET.into()),
            }],
            truncated: false,
            replaced: false,
        };
        let secret = Card::Secret {
            label: SECRET.into(),
            reason: SECRET.into(),
            placeholder: Some(SECRET.into()),
            url: None,
            origin: None,
            remember: None,
        };
        for asked in [form, permission, secret] {
            let (cleaned, _) = card(&asked, &redact).expect("shown");
            let text = serde_json::to_string(&cleaned).unwrap();
            assert!(!text.contains("canary"), "{text}");
            assert!(text.contains("<secret>"), "{text}");
        }
    }

    #[test]
    fn an_answer_gets_the_askers_own_label_back() {
        let (cleaned, _) = shown(json!({
            "kind": "form",
            "fields": [{"type": "choice", "key": "q1", "question": "?", "options": [
                {"label": format!("Avec {SECRET}")}, {"label": "Sans"},
            ]}],
        }));
        let (_, labels) = cleaned.expect("shown");
        let answer = |selected: &str| Response::Form {
            values: [(
                "q1".to_owned(),
                FieldValue::Choice(ChoiceAnswer {
                    selected: vec![selected.to_owned()],
                    ..ChoiceAnswer::default()
                }),
            )]
            .into(),
        };
        for (selected, own) in [("Avec <secret>", "Avec canary-value"), ("Sans", "Sans")] {
            let mut response = answer(selected);
            labels.restore(&mut response);
            assert_eq!(response, answer(own));
        }
    }

    /// The answer names an option by its id, so an id cannot be changed.
    #[test]
    fn a_permission_option_id_with_a_secret_refuses_the_card() {
        let (refused, _) = shown(json!({
            "kind": "permission",
            "title": "t",
            "options": [{"id": SECRET, "kind": "allow_once"}],
        }));
        let refused = refused.expect_err("refused").to_string();
        assert!(refused.contains("the identifier of an option"), "{refused}");
        assert!(!refused.contains("canary"), "{refused}");
    }

    #[test]
    fn a_text_that_cannot_change_refuses_the_card() {
        let url = format!("https://example.com/{SECRET}");
        let secret =
            |url: Option<&str>, origin: Option<&str>, remember: Option<Remember>| Card::Secret {
                label: "l".into(),
                reason: "r".into(),
                placeholder: None,
                url: url.map(str::to_owned),
                origin: origin.map(str::to_owned),
                remember,
            };
        let remember = |name: &str, origin: &str| {
            Some(Remember {
                name: name.into(),
                origin: origin.into(),
                replaces: false,
            })
        };
        for asked in [
            secret(Some(&url), None, None),
            secret(None, Some(&url), None),
            secret(None, None, remember(SECRET, "https://example.com")),
            secret(None, None, remember("name", &url)),
        ] {
            let refused = card(&asked, &redact).expect_err("refused");
            assert!(!refused.to_string().contains("canary"), "{refused}");
        }
        let (refused, _) = shown(json!({
            "kind": "form",
            "fields": [{"type": "toggle", "key": SECRET, "title": "t"}],
        }));
        assert!(refused.is_err());
        // Two options that would read the same: the answer could not tell them apart.
        let (refused, _) = shown(json!({
            "kind": "form",
            "fields": [{"type": "choice", "key": "q1", "question": "?", "options": [
                {"label": SECRET}, {"label": "<secret>"},
            ]}],
        }));
        let refused = refused.expect_err("refused").to_string();
        assert!(refused.contains("read the same"), "{refused}");
        assert!(holds(&json!({"a": [{"b": SECRET}]}), &redact));
        assert!(holds(&json!({ SECRET: 1 }), &redact));
        assert!(!holds(&json!({"a": [1, null, "b"]}), &redact));
    }
}
