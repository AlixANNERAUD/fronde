# Connect a service in the browser

1. Install the Fronde extension in Chrome, Edge, Firefox or Zen.
2. Sign in to your node. Open **Mes connexions** and select **Navigateurs**, or open
   `/auth/browser` on the node. Select **Créer un code**.
3. Enter the node address and code in the extension. Select **Appairer**. Use HTTPS for a
   remote node. You can use HTTP for a node at `localhost` or a loopback address.
4. Ask Fronde to connect the service, or run this command from a thread:

   ```sh
   fronde services connect inventory --start https://inventory.example.org/sign-in
   ```

5. Open **Connecter inventory** in the extension. Allow the site and sign in in the Fronde
   window. When you are signed in, confirm in the extension or on the card in the chat.

For a bank, add `--bank` to set the service to read-only. Use `fronde services ls` to
find the host and port for the gateway. If several browsers are connected, copy the device
identifier from `/auth/browser` and pass `--device <identifier>`. The command returns
the tab number after confirmation. If the service uses a direct connection, confirmation
switches it to the browser. To add an API origin to the service, run this command:

```sh
fronde services add <service> --origin <url> --credential none
```

## Give the node access when the browser is closed

Run `fronde services export-cookies inventory` and approve the export in the extension.
Fronde uses the exported cookies when no browser is connected. A site can reject the
cookies when they come from the node's address. Export the cookies again when they expire.

## Revoke a device

Go to `/auth/browser` and select **Révoquer** next to the device.
