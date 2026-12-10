# Connect a service with Copy as cURL

1. Sign in to the service in your browser. Open the **Network** panel in the browser's
   developer tools.
2. Use the site to make an authenticated API `GET` request. Select it in the panel and
   copy it with **Copy as cURL (bash)**. The setup card accepts up to 16 KiB.
3. Run `fronde services add inventory --origin https://api.example.org --credential curl`
   with the origin of the copied request.
4. Paste the command in the masked field on the card. Select how long Fronde keeps the
   credentials: `24 h`, `30 jours` or `Toujours`. `30 jours` is selected first. Select
   **Enregistrer**. Fronde reads the headers and cookies from the command. It does not execute
   the command.
5. Check the service with a read request through the
   [service gateway](../explanation/services.md#call-an-origin).

Repeat these steps if the captured credentials expire. The site can end the session before the
lifetime that you chose. Credentials kept for `24 h` are in memory only, so repeat the steps
after a restart of the node. See
[Credential lifetime](../explanation/services.md#credential-lifetime).
