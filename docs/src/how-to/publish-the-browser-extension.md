# Publish the browser extension

These steps are for the owner of the project. Store accounts, fees and reviews are outside the
repository, and no task publishes anything.

## Before the first publication

- Choose the Firefox add-on identifier. It is `browser-extension@fronde` in
  `extension/wxt.config.ts`, and it cannot change after the first signature.
- Write a privacy policy page and host it. Both stores ask for one, because the extension reads
  cookies and page content. It must say that the data goes only to the node that the person paired.
- For each upload, raise `version` in `extension/package.json`, then run `mise run extension-test`.

## Chrome Web Store

1. Register a developer account in the
   [developer dashboard](https://chrome.google.com/webstore/devconsole). Google asks a one-time fee.
2. Package the build:

   ```sh
   mise run extension-build
   (cd extension/dist/chromium && zip -r ../fronde-chromium.zip .)
   ```

3. Create an item and upload `extension/dist/fronde-chromium.zip`.
4. Fill in the listing and the privacy form. State one purpose: "connect the browser to the
   person's own Fronde server". Justify each permission with the table in
   [Browser extension](../reference/browser-extension.md). The extension runs no remote code.
5. Choose the visibility **Unlisted** or **Private**, and submit for review. The optional access to
   all sites makes the review longer.

For Edge, upload the same file in
[Partner Center](https://partner.microsoft.com/dashboard/microsoftedge). Edge can also install from
the Chrome Web Store.

## Firefox and Zen (addons.mozilla.org)

A signed package installs permanently. An **unlisted** signature does not list the extension in the
public directory.

1. Create a [Mozilla add-on developer account](https://addons.mozilla.org/developers/) and an API
   key.
2. Build and check the package:

   ```sh
   mise run extension-build
   npx web-ext@10.9.0 lint --source-dir extension/dist/firefox
   ```

   The linter reports one warning about Firefox for Android, which is not a target.

3. Prepare the source archive. Mozilla asks for the sources of a bundled extension:

   ```sh
   git archive --output extension/dist/fronde-source.zip HEAD:extension
   ```

   The build instructions for the reviewer are: Node.js 22, `npm ci`, `npm run build`.

4. Sign. Give the key through the environment, not on the command line:

   ```sh
   read -rs WEB_EXT_API_KEY && read -rs WEB_EXT_API_SECRET
   export WEB_EXT_API_KEY WEB_EXT_API_SECRET
   npx web-ext@10.9.0 sign --channel unlisted --source-dir extension/dist/firefox \
     --artifacts-dir extension/dist/signed --upload-source-code extension/dist/fronde-source.zip
   ```

5. Give the package to your node.

### Give the package to your node

The node serves the signed package to your own browser, and the chat then installs it with one
button. Fronde signs nothing and holds no signing key.

| Node | Where the package goes |
| --- | --- |
| In a checkout of the repository | Nothing to do: the node serves the newest `.xpi` file of `extension/dist/signed`. |
| Container image | Sign before you build the image: the build copies `extension/dist/signed` into it. |
| Any other node | Copy the `.xpi` file to the node and set [`[browser] firefox_package`](../reference/configuration.md#browser). |

`mise run extension-build` keeps `extension/dist/signed`. Mozilla signs a version only once, so
keep the signed file. Raise `version` before the next signature.

The manifest declares to Mozilla that the extension transmits authentication information, website
activity and website content. Keep this declaration true when the behaviour changes.
