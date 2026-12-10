//! The owner's choice of how long a service credential lasts, on the card that takes it.

use fronde_db::secret_store::MAX_IN_MEMORY;
use fronde_protocol::{ChoiceOption, Field, FieldValue};
use std::collections::BTreeMap;
use std::time::Duration;

const KEY: &str = "lifetime";
const HOUR: u64 = 60 * 60;

/// The lifetime that keeps a credential in memory for a day.
pub const A_DAY: Duration = Duration::from_secs(24 * HOUR);
/// The lifetime that a browser's session is offered first.
pub const A_MONTH: Duration = Duration::from_secs(30 * 24 * HOUR);

/// The lifetimes that one card offers; `None` is no end.
pub struct LifetimeChoice {
    offered: Vec<Option<Duration>>,
    default: Option<Duration>,
}

impl LifetimeChoice {
    /// A day, 30 days or always, and `default`, picked when the card opens, if it is another.
    pub fn new(default: Option<Duration>) -> Self {
        let mut offered = vec![Some(A_DAY), Some(A_MONTH)];
        if let Some(other) = default
            && !offered.contains(&default)
        {
            offered.push(Some(other));
            offered.sort_unstable();
        }
        offered.push(None);
        Self { offered, default }
    }

    pub fn field(&self) -> Field {
        Field::Choice {
            key: KEY.to_owned(),
            header: None,
            question: "Durée de conservation".to_owned(),
            options: self
                .offered
                .iter()
                .map(|&lifetime| ChoiceOption {
                    label: label(lifetime),
                    description: Some(consequence(lifetime).to_owned()),
                    preview: None,
                    recommended: false,
                })
                .collect(),
            multi: false,
            other: false,
            required: true,
            note: false,
            default: Some(label(self.default)),
        }
    }

    /// The lifetime picked in the card's `values`; the outer `None` if they pick none of those
    /// offered.
    pub fn picked(&self, values: &BTreeMap<String, FieldValue>) -> Option<Option<Duration>> {
        let Some(FieldValue::Choice(answer)) = values.get(KEY) else {
            return None;
        };
        let picked = answer.selected.first()?;
        self.offered
            .iter()
            .copied()
            .find(|&lifetime| label(lifetime) == *picked)
    }
}

fn label(lifetime: Option<Duration>) -> String {
    match lifetime.map(|lifetime| lifetime.as_secs() / HOUR) {
        None => "Toujours".to_owned(),
        Some(hours) if hours > 24 && hours % 24 == 0 => format!("{} jours", hours / 24),
        Some(hours) => format!("{hours} h"),
    }
}

fn consequence(lifetime: Option<Duration>) -> &'static str {
    match lifetime {
        Some(lifetime) if lifetime <= MAX_IN_MEMORY => {
            "En mémoire seulement : perdu si le nœud redémarre."
        }
        Some(_) => "Chiffré dans la base du nœud, puis effacé.",
        None => "Chiffré dans la base du nœud, jusqu'à la suppression du service.",
    }
}
