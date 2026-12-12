//! The central's own pages: plain HTML forms, in French as the interface is. Every value from a
//! person or a node is escaped.

use fronde_entity::central::nodes::Model as Node;

/// The text of a page when something failed on the central's side.
pub(crate) const UNAVAILABLE: &str = "Impossible pour le moment ; réessaie plus tard.";

/// The text of a page when the browser sent a sign-in cookie twice.
pub(crate) const DUPLICATE_COOKIE: &str = "Ce navigateur envoie deux cookies de connexion. \
Efface les cookies de ce site, puis reconnecte-toi.";

/// One node on the person's page.
pub(crate) struct NodeRow<'a> {
    pub node: &'a Node,
    pub connected: bool,
    /// The node this browser shows.
    pub shown: bool,
}

const STYLE: &str = "body{font-family:system-ui,sans-serif;max-width:40rem;margin:2rem auto;\
padding:0 1rem;line-height:1.5;color:#1f2937;background:#fff}\
@media (prefers-color-scheme:dark){body{color:#e5e7eb;background:#111827}}\
input,button{font:inherit;padding:.4rem .6rem;margin:.2rem 0}\
li{margin:.6rem 0}form.inline{display:inline}code,.code{font-family:ui-monospace,monospace}\
.code{font-size:1.6rem;letter-spacing:.1rem}.muted{opacity:.7}.notice{font-weight:600}";

fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"fr\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title}</title><style>{STYLE}</style></head><body>{body}</body></html>"
    )
}

/// `text` safe inside HTML text and attribute values.
pub(crate) fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            c => escaped.push(c),
        }
    }
    escaped
}

pub(crate) fn sign_in(error: Option<&str>, oidc: bool) -> String {
    let error = error.map_or_else(String::new, |error| {
        format!("<p class=\"notice\">{}</p>", escape(error))
    });
    let other = if oidc {
        "<form method=\"post\" action=\"/central/oidc/start\">\
         <button>Se connecter avec mon fournisseur d’identité</button></form><p>ou</p>"
    } else {
        ""
    };
    page(
        "Fronde : connexion",
        &format!(
            "<h1>Fronde</h1>{error}{other}\
             <form method=\"post\" action=\"/central/sign-in\">\
             <p><label>Nom<br><input name=\"name\" autocomplete=\"username\" required \
             autocapitalize=\"none\"></label></p>\
             <p><label>Mot de passe<br><input name=\"password\" type=\"password\" \
             autocomplete=\"current-password\" required></label></p>\
             <p><button>Se connecter</button></p></form>"
        ),
    )
}

/// The person's page: their nodes, a form to add one, and the password form.
pub(crate) fn home(name: &str, nodes: &[NodeRow<'_>], notice: Option<&str>) -> String {
    let notice = notice.map_or_else(String::new, |notice| {
        format!("<p class=\"notice\">{}</p>", escape(notice))
    });
    let mut list = String::new();
    for row in nodes {
        let node = row.node;
        let id = escape(&node.id);
        let state = if row.connected {
            "en ligne".to_owned()
        } else {
            match node.last_seen {
                Some(seen) => format!("hors ligne, vue le {}", seen.format("%d/%m/%Y à %H:%M UTC")),
                None => "hors ligne, jamais connectée".to_owned(),
            }
        };
        let shown = if row.shown { " (affichée ici)" } else { "" };
        list.push_str(&format!(
            "<li><strong>{name}</strong> <span class=\"muted\">{platform}, {state}{shown}</span><br>\
             <form class=\"inline\" method=\"post\" action=\"/central/open\">\
             <input type=\"hidden\" name=\"node\" value=\"{id}\"><button>Ouvrir</button></form> \
             <form class=\"inline\" method=\"post\" action=\"/central/remove\" \
             onsubmit=\"return confirm('Retirer cette machine ?')\">\
             <input type=\"hidden\" name=\"node\" value=\"{id}\"><button>Retirer</button></form></li>",
            name = escape(&node.name),
            platform = escape(&node.platform),
        ));
    }
    if nodes.is_empty() {
        list.push_str("<li class=\"muted\">Aucune machine pour le moment.</li>");
    }
    page(
        "Fronde : mes machines",
        &format!(
            "<h1>Bonjour {name}</h1>{notice}<h2>Mes machines</h2><ul>{list}</ul>\
             <form method=\"post\" action=\"/central/pair\"><button>Ajouter une machine</button>\
             </form>\
             <h2>Mot de passe</h2>\
             <form method=\"post\" action=\"/central/password\">\
             <p><label>Mot de passe actuel<br><input name=\"current\" type=\"password\" \
             autocomplete=\"current-password\" required></label></p>\
             <p><label>Nouveau mot de passe<br><input name=\"new\" type=\"password\" \
             autocomplete=\"new-password\" required></label></p>\
             <p><label>Encore une fois<br><input name=\"again\" type=\"password\" \
             autocomplete=\"new-password\" required></label></p>\
             <p><button>Changer le mot de passe</button></p></form>\
             <form method=\"post\" action=\"/central/sign-out\"><button>Se déconnecter</button>\
             </form>",
            name = escape(name),
        ),
    )
}

/// A new pairing code, and the command that uses it on the machine to add.
pub(crate) fn pairing_code(code: &str, origin: &str) -> String {
    let minutes = crate::nodes::CODE_LIFETIME.as_secs() / 60;
    page(
        "Fronde : ajouter une machine",
        &format!(
            "<h1>Ajouter une machine</h1>\
             <p>Code, valable {minutes} minutes et une seule fois :</p>\
             <p class=\"code\">{code}</p>\
             <p>Sur la machine, arrête <code>fronde serve</code> si le service tourne.</p>\
             <p><code>fronde link {origin} --code {code} --config fronde.toml</code></p>\
             <p>Adapte le chemin du fichier, puis démarre <code>fronde serve</code>.</p>\
             <p><a href=\"/central/\">Retour à mes machines</a></p>",
            code = escape(code),
            origin = escape(origin),
        ),
    )
}

/// The page of a node that is not connected.
pub(crate) fn offline(name: &str) -> String {
    page(
        "Fronde : hors ligne",
        &format!(
            "<h1>{name} est hors ligne</h1>\
             <p>Cette machine n'est pas connectée au central. Démarre Fronde sur elle, ou \
             choisis une autre machine.</p><p><a href=\"/central/\">Mes machines</a></p>",
            name = escape(name),
        ),
    )
}

/// A page with one message.
pub(crate) fn message(text: &str) -> String {
    page(
        "Fronde",
        &format!(
            "<p>{}</p><p><a href=\"/central/\">Mes machines</a></p>",
            escape(text)
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_escaped() {
        assert_eq!(
            escape("<a href=\"x\">'&'</a>"),
            "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;"
        );
        let html = offline("<script>");
        assert!(!html.contains("<script>"));
    }
}
