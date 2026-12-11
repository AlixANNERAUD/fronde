//! What the configuration, the server and the settings page share about OpenCode accounts.
//!
//! An OpenCode account connects one or more model providers, each under the id OpenCode gives it:
//! with an API key, or with a sign-in that OpenCode runs itself.

/// The provider id of OpenCode threads and accounts.
pub const PROVIDER: &str = "opencode";

/// The origin a stored API key of an OpenCode account is stored for. It is one origin for every
/// model provider: OpenCode opens the key, and chooses where it goes.
pub const ORIGIN: &str = "https://opencode.ai";

/// A sign-in that OpenCode runs and that needs no browser on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignInMethod {
    /// OpenCode's id of the model provider.
    pub id: &'static str,
    /// What the chat and the settings page call it.
    pub name: &'static str,
    /// The method's label, as `opencode auth login --method` takes it.
    pub method: &'static str,
    /// Typed on the login program's input: its answer to the questions asked before the code.
    pub input: Option<&'static str>,
}

/// The sign-ins Fronde offers. OpenCode's other sign-ins need a browser on this machine. None of
/// them is a Claude subscription: that goes through the Claude provider.
pub const SIGN_INS: [SignInMethod; 3] = [
    SignInMethod {
        id: "github-copilot",
        name: "GitHub Copilot",
        method: "Login with GitHub Copilot",
        // Takes the first deployment type, GitHub.com.
        input: Some("\r"),
    },
    SignInMethod {
        id: "openai",
        name: "ChatGPT",
        method: "ChatGPT Pro/Plus (headless)",
        input: None,
    },
    SignInMethod {
        id: "xai",
        name: "SuperGrok",
        method: "SuperGrok Subscription",
        input: None,
    },
];

/// The sign-in of the model provider `id`.
pub fn sign_in(id: &str) -> Option<&'static SignInMethod> {
    SIGN_INS.iter().find(|method| method.id == id)
}

/// The variables OpenCode's model catalog names for the keys of common model providers.
const KEY_VARIABLES: [(&str, &str); 20] = [
    ("anthropic", "ANTHROPIC_API_KEY"),
    ("openai", "OPENAI_API_KEY"),
    ("openrouter", "OPENROUTER_API_KEY"),
    ("google", "GOOGLE_GENERATIVE_AI_API_KEY"),
    ("mistral", "MISTRAL_API_KEY"),
    ("groq", "GROQ_API_KEY"),
    ("deepseek", "DEEPSEEK_API_KEY"),
    ("xai", "XAI_API_KEY"),
    ("togetherai", "TOGETHER_API_KEY"),
    ("fireworks-ai", "FIREWORKS_API_KEY"),
    ("cerebras", "CEREBRAS_API_KEY"),
    ("cohere", "COHERE_API_KEY"),
    ("perplexity", "PERPLEXITY_API_KEY"),
    ("moonshotai", "MOONSHOT_API_KEY"),
    ("zai", "ZHIPU_API_KEY"),
    ("nvidia", "NVIDIA_API_KEY"),
    ("huggingface", "HF_TOKEN"),
    ("deepinfra", "DEEPINFRA_API_KEY"),
    ("vercel", "AI_GATEWAY_API_KEY"),
    ("opencode", "OPENCODE_API_KEY"),
];

/// The variable the key of the model provider `id` reaches OpenCode in. Fronde also writes it in
/// OpenCode's configuration, so a model provider with no known variable works too.
pub fn key_variable(id: &str) -> String {
    KEY_VARIABLES
        .iter()
        .find(|(known, _)| *known == id)
        .map_or_else(
            || {
                let id: String = id
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() {
                            c.to_ascii_uppercase()
                        } else {
                            '_'
                        }
                    })
                    .collect();
                format!("FRONDE_OPENCODE_KEY_{id}")
            },
            |(_, variable)| (*variable).to_owned(),
        )
}

/// Whether `id` can be the id of a model provider: lowercase letters, digits, `-`, `.` and `_`,
/// at most 64, starting with a letter or a digit.
pub fn is_model_provider(id: &str) -> bool {
    id.len() <= 64
        && id
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_')
        })
}

/// The longest `provider/model` an account may name.
const MAX_MODEL: usize = 256;

/// The model provider of `model`, written as OpenCode names a model, `provider/model`; the model's
/// own part may hold more slashes. `None` when `model` is not written so.
pub fn model_provider(model: &str) -> Option<&str> {
    let (provider, name) = model.split_once('/')?;
    let one_word = !model.chars().any(|c| c.is_whitespace() || c.is_control());
    (model.len() <= MAX_MODEL && one_word && !name.is_empty() && is_model_provider(provider))
        .then_some(provider)
}

/// Whether `key` is the token of a Claude subscription (`claude setup-token`), which Fronde
/// never gives to OpenCode: that subscription goes through the Claude provider.
pub fn is_claude_subscription_token(key: &str) -> bool {
    key.starts_with("sk-ant-oat")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_go_in_the_variable_of_their_model_provider() {
        assert_eq!(key_variable("openrouter"), "OPENROUTER_API_KEY");
        assert_eq!(key_variable("anthropic"), "ANTHROPIC_API_KEY");
        assert_eq!(key_variable("openai"), "OPENAI_API_KEY");
        assert_eq!(
            key_variable("some-new.one"),
            "FRONDE_OPENCODE_KEY_SOME_NEW_ONE"
        );
    }

    #[test]
    fn no_sign_in_is_a_claude_subscription() {
        assert!(sign_in("anthropic").is_none());
        assert!(SIGN_INS.iter().all(|method| !method.id.contains("anthropic")
            && !method.method.contains("Claude")));
        assert!(is_claude_subscription_token("sk-ant-oat01-abc"));
        assert!(!is_claude_subscription_token("sk-ant-api03-abc"));
    }

    #[test]
    fn a_model_is_written_as_its_provider_and_its_name() {
        for (model, provider) in [
            ("openai/gpt-5", "openai"),
            ("openrouter/anthropic/claude-sonnet-4.5", "openrouter"),
        ] {
            assert_eq!(model_provider(model), Some(provider), "{model}");
        }
        for model in [
            "gpt-5",
            "openai/",
            "/gpt-5",
            "OpenAI/gpt-5",
            "openai/gpt 5",
            "",
        ] {
            assert_eq!(model_provider(model), None, "{model}");
        }
    }

    #[test]
    fn a_model_provider_id_is_a_short_word() {
        for id in ["openai", "github-copilot", "302ai", "a.b_c"] {
            assert!(is_model_provider(id), "{id}");
        }
        for id in ["", "-x", "Open", "a b", "a/b", "a\"b", &"a".repeat(65)] {
            assert!(!is_model_provider(id), "{id}");
        }
    }
}
