# Change settings in the chat

The gear (*Réglages*) in the chat's header opens `/settings`. The page covers the everyday
settings, so you do not need the command line or `fronde.toml` for them. It needs the same sign-in
as the chat.

## Accounts

*Comptes des abonnements* lists each account of `fronde.toml`: its provider, whether it is
the default, whether it is signed in, and the last usage reading of its subscription windows.

### Add an account

1. Select *Ajouter un compte*.
2. Choose the provider and type a name: a lowercase letter, then letters, digits or `_`.
3. Select *Ajouter*.

Fronde writes the `[accounts.<name>]` section to `fronde.toml` and keeps the rest of the file,
comments included. A Claude account gets `oauth_token = { stored = "<name>" }`. When the
provider had one account, that account gets `default = true`, so that the same subscription
still pays. A file with no `[accounts]` section gets one for the account it had.

An OpenCode account starts with no model provider. Select *Ajouter un fournisseur de modèles* on
it, then choose a sign-in, or an API key and paste it. Once it has one, *Modèle par défaut* takes
the model of its conversations that name none, as `provider/model` (see
[Choose the default model](connect-an-opencode-account.md#choose-the-default-model)).

**Restart Fronde** to run conversations on the new account, a new model provider or a new default
model. You can sign it in before the restart.

### Sign an account in

Select *Se connecter* on the account:

- **Codex**: the page shows a button to OpenAI's page and the code to type there. This is the
  sign-in of `fronde account login`.
- **Antigravity**: the page shows a button to Google's page. Paste the authorization code, or the
  complete callback address, into the field.
- **Claude**: paste the token that `claude setup-token` prints. Fronde stores it in `fronde.db`,
  sealed for Claude's API, and never shows it again.

- **OpenCode**: each model provider has its own button. A sign-in shows a button to the
  provider's page and the code to type there. *Changer la clé* stores a new API key.

A Claude account whose token comes from a file or an environment variable has no button: change
the token there. The same applies to an API key of an OpenCode account.

### Remove an account

Select *Retirer*, then *Retirer le compte*. Fronde removes the section from `fronde.toml`, and
deletes the account's sign-in: the stored token of a Claude account (unless another account reads
it), the credential file of a Codex or Antigravity account, or the sign-ins and the stored API
keys of an OpenCode account. A token in a file or a variable stays. Restart Fronde to stop using
the account.

Fronde refuses to remove the only account, or the default account of a provider that has two
other accounts or more. For the latter, set `default = true` on another account in `fronde.toml`
first.

## Scheduled tasks

*Tâches planifiées* lists each task with its rule, provider, next run and last run.

- Select *Mettre en pause* and confirm to stop future runs. The task shows *En pause*
  instead of a next run, even after a restart.
- Select *Reprendre* and confirm to resume at the next time in the rule. Fronde does not run
  the task for dates missed during the pause.
- Select *Supprimer* and confirm to delete a task.

Pausing or deleting a task leaves runs that already started alone.

The page does not create tasks. Ask for them in the chat: see
[Set up a recurring task](set-up-a-recurring-task.md).

## Password

*Mot de passe de l'interface* changes the password of the sign-in page. Type the current one and
the new one twice. The new password has at least 12 characters, and it differs from
`server.token`.

Fronde writes it to the file that `[web] password` names. Every other browser is signed out at
once; the one you use stays signed in. A password from an environment variable cannot be changed
here: change the variable and restart Fronde. The page offers no change with
`[web] auth = "none"`, or through a [central](set-up-a-central.md).

## When it fails

- *Fronde ne peut pas écrire fronde.toml*: the file is read-only (a mounted file) or a link. Make
  the change by hand.
- *fronde.toml ne se charge pas*: `fronde check` says why.
- *Impossible de lancer la connexion*: the provider's program is not on the agent's `PATH`. The
  server's log gives the cause.
