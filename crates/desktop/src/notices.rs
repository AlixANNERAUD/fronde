//! What the application says in a system notification when a card waits for the owner.

use fronde_protocol::request::RequestId;
use fronde_requests::PendingCard;
use std::collections::HashSet;

/// The title of every notification.
pub const TITLE: &str = "Fronde attend ta réponse";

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

/// The system may show this on a locked screen. Keep all card text in the app.
pub fn body(new: &[&PendingCard]) -> Option<String> {
    match new {
        [] => None,
        [_] => Some("Ouvre Fronde pour voir la demande.".to_owned()),
        many => Some(format!("{} demandes attendent ta réponse", many.len())),
    }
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
    fn a_replacement_with_the_same_label_is_new_once() {
        let mut seen = HashSet::new();
        for id in [7, 8] {
            let pending = [secret(id, "Jeton du compte privé")];
            let new = fresh(&mut seen, &pending);
            assert_eq!(new.iter().map(|card| card.id).collect::<Vec<_>>(), [id]);
            assert_eq!(
                body(&new).as_deref(),
                Some("Ouvre Fronde pour voir la demande.")
            );
            let repeated = fresh(&mut seen, &pending);
            assert!(repeated.is_empty());
            assert_eq!(body(&repeated), None);
        }
    }

    #[test]
    fn system_notifications_keep_card_details_in_the_app() {
        let permission = card(
            1,
            serde_json::json!({
                "kind": "permission", "title": "Lire paie.pdf",
                "options": [{"id": "yes", "kind": "allow_once"}]
            }),
        );
        let form = |id, message| {
            card(
                id,
                serde_json::json!({"kind": "form", "message": message, "fields": [
                    {"type": "toggle", "key": "k", "title": "Inviter Camille ?"}
                ]}),
            )
        };
        let requests = [
            permission,
            form(2, "Planning privé"),
            form(3, ""),
            secret(4, "Jeton du compte privé"),
        ];
        assert_eq!(TITLE, "Fronde attend ta réponse");
        for request in &requests {
            assert_eq!(
                body(&[request]).unwrap(),
                "Ouvre Fronde pour voir la demande."
            );
        }
        assert_eq!(body(&[]), None);
        assert_eq!(
            body(&[&requests[0], &requests[1]]).unwrap(),
            "2 demandes attendent ta réponse"
        );
    }
}
