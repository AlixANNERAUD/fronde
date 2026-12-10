# Connect a service with an API token

1. Find the origin of the service's official API and create an API token with the access
   needed for the task.
2. Run `fronde services add inventory --origin https://api.example.org`. If the service uses
   a different header, add an option such as `--header X-API-Key`. For an authorization
   scheme other than Bearer, use `--header Authorization` and enter the complete value
   including its scheme.
3. Enter the token in the masked field on the card in the chat. Select how long Fronde keeps
   it: `24 h`, `30 jours` or `Toujours`. `Toujours` is selected first. Select **Enregistrer**.
4. Check the service with `fronde services ls`. Make a read request through the
   [service gateway](../explanation/services.md#call-an-origin).

Run the same setup command to replace an expired token for that origin. A token kept for
`24 h` is in memory only, so run the command again after a restart of the node. See
[Credential lifetime](../explanation/services.md#credential-lifetime).
