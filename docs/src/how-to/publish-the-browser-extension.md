# Publish the browser extension

These steps are for the owner of the project. Store accounts, fees and reviews are outside the
repository, and no task publishes anything.

## Before the first publication

- Choose the Firefox add-on identifier. It is `browser-extension@fronde` in
  `extension/wxt.config.ts`, and it cannot change after the first signature.
- Write a privacy policy page and host it. Both stores ask for one, because the extension reads
  cookies and page content. It must say that the data goes only to the node that the person paired.
- For each upload, raise `version` in `extension/package.json`, then run `mise run extension-test`.

## Build the packages

From the root of the repository:

```sh
mise run extension-build
npm run --prefix extension zip
```

[WXT](https://wxt.dev), the build tool of the extension, writes three files in `extension/dist`:

| File | Content |
| --- | --- |
| `fronde-<version>-chromium.zip` | The package for Chrome and Edge. |
| `fronde-<version>-firefox.zip` | The package for Firefox and Zen. |
| `fronde-<version>-sources.zip` | The sources that Mozilla asks for with a bundled extension. |

The sources archive takes the files of the working directory, not of git. Build from a clean
checkout, and read the list of files that the command prints. The build instructions for the
reviewer are: Node.js 22, `npm ci`, `npm run build`.

## Give the store keys to `wxt submit`

`wxt submit` uploads a package to a store. Give each key through an environment variable. Do not
write a key on a command line, and never commit one.

Do not use `wxt submit init`: it writes the keys in `extension/.env.submit`. The tool reads that
file when it exists. Git and the container build ignore it.

Add `--dry-run` to a `wxt submit` command to check the keys without an upload.

## Chrome Web Store

1. Register a developer account in the
   [developer dashboard](https://chrome.google.com/webstore/devconsole). Google asks a one-time fee.
2. For the first version, create an item and upload the `chromium` package in the dashboard.
3. Fill in the listing and the privacy form. State one purpose: "connect the browser to the
   person's own Fronde server". Justify each permission with the table in
   [Browser extension](../reference/browser-extension.md). The extension runs no remote code.
4. Choose the visibility **Unlisted** or **Private**, and submit for review. The optional access to
   all sites makes the review longer.

`wxt submit` can send the next versions. It updates an item that exists:

1. Create a service account for the
   [Chrome Web Store API](https://developer.chrome.com/docs/webstore/service-accounts), and add its
   address to the developer account in the dashboard.
2. Download its JSON key file. Keep the file outside the repository.
3. In `extension/`, set the variables and send the package. Set `CHROME_API_VERSION` to `v2`: the
   default of the tool is an API that Google has shut down.

   ```sh
   export CHROME_API_VERSION=v2
   export CHROME_PUBLISHER_ID=<publisher> CHROME_EXTENSION_ID=<item>
   export CHROME_SERVICE_ACCOUNT_CLIENT_EMAIL="$(jq -r .client_email <key file>)"
   export CHROME_SERVICE_ACCOUNT_PRIVATE_KEY="$(jq -r .private_key <key file>)"
   npx wxt submit --chrome-zip dist/fronde-<version>-chromium.zip
   ```

For Edge, upload the `chromium` package in
[Partner Center](https://partner.microsoft.com/dashboard/microsoftedge). Edge can also install from
the Chrome Web Store.

## Firefox and Zen (addons.mozilla.org)

A signed package installs permanently. An **unlisted** signature does not list the extension in the
public directory.

1. Create a [Mozilla add-on developer account](https://addons.mozilla.org/developers/) and an API
   key.
2. [Build the packages](#build-the-packages) and check the Firefox one:

   ```sh
   npx web-ext@10.9.0 lint --source-dir extension/dist/firefox
   ```

   The linter reports one warning about Firefox for Android, which is not a target.

3. Sign. Give the key through the environment, not on the command line:

   ```sh
   read -rs WEB_EXT_API_KEY && read -rs WEB_EXT_API_SECRET
   export WEB_EXT_API_KEY WEB_EXT_API_SECRET
   npx web-ext@10.9.0 sign --channel unlisted --source-dir extension/dist/firefox \
     --artifacts-dir extension/dist/signed \
     --upload-source-code extension/dist/fronde-<version>-sources.zip
   ```

4. Give the package to your node.

Use `web-ext sign` for your node: it waits for the signature and downloads the signed `.xpi` file.

### Upload with `wxt submit`

`wxt submit` can also upload a version of an add-on that exists, on the unlisted channel. It does
not download the signed file: get the `.xpi` file from the developer hub of addons.mozilla.org and
put it in `extension/dist/signed`. Mozilla signs a version only once, so use one of the two
commands for a version.

In `extension/`, with the API key of step 1 (the issuer, then the secret):

```sh
read -rs FIREFOX_JWT_ISSUER && read -rs FIREFOX_JWT_SECRET
export FIREFOX_JWT_ISSUER FIREFOX_JWT_SECRET
npx wxt submit --firefox-channel unlisted --firefox-extension-id browser-extension@fronde \
  --firefox-zip dist/fronde-<version>-firefox.zip \
  --firefox-sources-zip dist/fronde-<version>-sources.zip
```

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
