//! What the application says in a system notification when a card waits for the owner.

use fronde_protocol::request::{Card, RequestId};
use fronde_requests::PendingCard;
use std::collections::HashSet;

/// The title of every notification.
pub const TITLE: &str = "Fronde attend ta réponse";

/// The longest body, in characters.
const MAX_BODY: usize = 200;

/// The cards of `pending` not in `seen`, which then holds exactly the pending ones.
pub fn fresh<'a>(
    seen: &mut HashSet<RequestId>,
    pending: &'a [PendingCard],
) -> Vec<&'a PendingCard> {
    let new = pending
        .iter()
        .filter(|card| !seen.contains(&card.id))
        .collect();
    *seen = pending.iter().map(|card| card.id).collect();
    new
}

/// The body of one notification for the new cards, `None` when there is none.
pub fn body(new: &[&PendingCard]) -> Option<String> {
    match new {
        [] => None,
        [one] => Some(describe(&one.card)),
        many => Some(format!("{} demandes attendent ta réponse", many.len())),
    }
}

/// One line that says what `card` asks. A card's texts may come from an agent or a server, and a
/// notification server may read markup: the characters of markup are escaped.
fn describe(card: &Card) -> String {
    let text = match card {
        Card::Permission { title, .. } => title,
        Card::Form {
            message, fields, ..
        } => match fields.first() {
            Some(field) if message.is_empty() => field.label(),
            _ => message,
        },
        Card::Secret { label, .. } => label,
    };
    let line: Vec<&str> = text.split_whitespace().collect();
    let line = line.join(" ");
    let short: String = line.chars().take(MAX_BODY).collect();
    let more = if short == line { "" } else { "…" };
    format!("{short}{more}")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: RequestId, card: serde_json::Value) -> PendingCard {
        PendingCard {
            id,
            topic: "main".to_owned(),
            turn: None,
            card: serde_json::from_value(card).unwrap(),
        }
    }

    fn secret(id: RequestId, label: &str) -> PendingCard {
        card(
            id,
            serde_json::json!({"kind": "secret", "label": label, "reason": "test"}),
        )
    }

    #[test]
    fn a_card_is_new_once() {
        let mut seen = HashSet::new();
        let first = [secret(1, "a")];
        assert_eq!(fresh(&mut seen, &first).len(), 1);
        assert!(fresh(&mut seen, &first).is_empty());
        let both = [secret(1, "a"), secret(2, "b")];
        let new = fresh(&mut seen, &both);
        assert_eq!(new.iter().map(|card| card.id).collect::<Vec<_>>(), [2]);
        // An answered card is forgotten.
        assert!(fresh(&mut seen, &[]).is_empty());
        assert!(seen.is_empty());
    }

    #[test]
    fn the_body_says_what_is_asked() {
        assert_eq!(body(&[]), None);
        let one = secret(1, "Jeton <b>d'accès</b> & co\nsuite");
        assert_eq!(
            body(&[&one]).unwrap(),
            "Jeton &lt;b&gt;d'accès&lt;/b&gt; &amp; co suite"
        );
        let form = card(
            2,
            serde_json::json!({"kind": "form", "fields": [
                {"type": "toggle", "key": "k", "title": "Continuer ?"}
            ]}),
        );
        assert_eq!(body(&[&form]).unwrap(), "Continuer ?");
        assert_eq!(
            body(&[&one, &form]).unwrap(),
            "2 demandes attendent ta réponse"
        );
        let long = secret(3, &"é".repeat(500));
        assert_eq!(body(&[&long]).unwrap().chars().count(), MAX_BODY + 1);
    }
}
