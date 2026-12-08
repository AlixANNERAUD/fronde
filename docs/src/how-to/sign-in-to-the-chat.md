# Sign in to the chat

One Fronde serves one person: you. This guide covers signing in to the chat page and signing out
of every browser.

## Sign in

Open Fronde's address. The sign-in page (*Connexion*) asks for:

- *Prénom*: leave it empty, or type `[data] user`.
- *Mot de passe*: the password of [`[web] password`](../reference/configuration.md#web).

A wrong password is answered after a second, with *Prénom ou mot de passe incorrect.* Five
mistakes, each within 15 minutes of the one before, lock sign-in for a minute (*Trop d'essais,
réessaie dans une minute.*).

## Sign out everywhere

Change the password (write a new one to the password file) and restart. Each session is bound to
the password, so every browser you were signed in on is signed out. Changing `server.token` does
the same.
