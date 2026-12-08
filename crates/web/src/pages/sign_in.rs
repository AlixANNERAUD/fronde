//! `/sign-in`: the password form. A plain form, posted to the server, which sends back here with
//! `?error=1` when the password is wrong.

use dioxus::prelude::*;

use crate::components::ui::{
    alert::{Alert, AlertVariant},
    button::Button,
    card::{Card, CardContent, CardHeader, CardTitle},
    input::{Input, InputType},
};

#[component]
pub fn SignInPage(error: String) -> Element {
    rsx! {
        document::Title { "Connexion · Fronde" }
        main { class: "mx-auto flex min-h-dvh w-full max-w-sm flex-col justify-center gap-6 p-4",
            p { class: "text-center text-2xl font-semibold", "Fronde" }
            Card {
                CardHeader {
                    CardTitle { "Connexion" }
                }
                CardContent {
                    form { method: "post", action: "/auth/sign-in", class: "grid gap-4",
                        // The server puts `error` in the address after a wrong password.
                        if !error.is_empty() {
                            Alert { variant: AlertVariant::Destructive, "Mot de passe incorrect." }
                        }
                        div { class: "grid gap-2",
                            label {
                                r#for: "password",
                                class: "text-sm leading-none font-medium select-none",
                                "Mot de passe"
                            }
                            Input {
                                r#type: InputType::Password,
                                id: "password",
                                name: "password",
                                autocomplete: "current-password",
                                autofocus: true,
                                required: true,
                            }
                        }
                        Button { button_type: "submit", class: "w-full", "Se connecter" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(error: &str) -> String {
        dioxus_ssr::render_element(rsx! { SignInPage { error } })
    }

    #[test]
    fn sign_in_asks_the_password_only() {
        let page = render("");
        assert!(page.contains(r#"method="post""#), "{page}");
        assert!(page.contains(r#"action="/auth/sign-in""#), "{page}");
        assert!(page.contains(r#"name="password""#), "{page}");
        assert!(!page.contains(r#"name="name""#), "{page}");
        assert!(
            page.contains(r#"autocomplete="current-password""#),
            "{page}"
        );
        assert!(page.contains("autofocus=true"), "{page}");
        assert!(page.contains("Se connecter"), "{page}");
        assert!(!page.contains(r#"role="alert""#), "{page}");

        let page = render("1");
        assert!(page.contains(r#"role="alert""#), "{page}");
        assert!(page.contains("Mot de passe incorrect."), "{page}");
    }
}
