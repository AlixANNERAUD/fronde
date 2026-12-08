# Summary

[Introduction](introduction.md)

# Tutorials

- [Your first chat](tutorials/first-chat.md)

# How-to guides

- [Sign in to the chat](how-to/sign-in-to-the-chat.md)
- [Choose the web interface](how-to/choose-the-web-interface.md)
- [Use the simple mode](how-to/use-simple-mode.md)
- [Read reports](how-to/read-reports.md)
- [Use several conversations](how-to/use-threads.md)
- [Run in Docker](how-to/run-in-docker.md)
- [Run as a systemd service](how-to/run-as-a-service.md)
- [Sign Fronde in to Claude](how-to/sign-in-to-claude.md)
- [Connect a Codex account](how-to/connect-a-codex-account.md)
- [Connect an agent over MCP](how-to/connect-an-agent-over-mcp.md)
- [Add upstream MCP servers](how-to/add-upstream-mcp-servers.md)
- [Configure the calendar](how-to/configure-calendar.md)
- [Enable Python](how-to/enable-python.md)
- [Call tools from a script](how-to/call-tools-from-a-script.md)
- [Store a secret](how-to/store-a-secret.md)
- [Set up an integration from the chat](how-to/set-up-an-integration-from-the-chat.md)
- [Connect a service with an API token](how-to/connect-a-service-with-a-token.md)
- [Connect a service with Copy as cURL](how-to/connect-a-service-with-copy-as-curl.md)
- [Index service operations](how-to/index-service-operations.md)
- [Run behind a reverse proxy](how-to/reverse-proxy.md)
- [Install the Fronde browser extension](how-to/install-the-browser-extension.md)
- [Publish the browser extension](how-to/publish-the-browser-extension.md)
- [Develop and contribute](how-to/develop.md)

# Reference

- [Configuration](reference/configuration.md)
- [Command line](reference/command-line.md)
- [Pages and endpoints](reference/endpoints.md)
- [Tools](reference/tools.md)
- [Instruction journal](reference/instruction-journal.md)
- [Data directory](reference/data-directory.md)
- [Component interface (WIT)](reference/wit-interface.md)
- [Component manifest](reference/component-manifest.md)
- [Container image](reference/container-image.md)
- [Browser extension](reference/browser-extension.md)

# Explanation

- [How Fronde works](explanation/architecture.md)
- [Security model](explanation/security.md)
- [Service gateway and writes](explanation/services.md)
- [Requests and cards](explanation/requests.md)
- [Threads and sub-agents](explanation/threads.md)
- [Memory](explanation/memory.md)
- [Why subscriptions and ACP](explanation/subscriptions.md)
- [Decisions](explanation/decisions/README.md)
  - [0001. Two binaries](explanation/decisions/0001-two-binaries.md)
  - [0002. One node serves one person](explanation/decisions/0002-one-node-one-person.md)
  - [0003. Web sign-in on a node](explanation/decisions/0003-web-sign-in.md)
  - [0004. Subscriptions only](explanation/decisions/0004-subscriptions-only.md)
  - [0005. Priorities](explanation/decisions/0005-priorities.md)
  - [0006. Nodes connect outbound to the central](explanation/decisions/0006-outbound-websocket.md)
  - [0007. React progressive web app](explanation/decisions/0007-react-pwa.md)
  - [0008. The ladder for outside services](explanation/decisions/0008-access-ladder.md)
  - [0009. The command-line client speaks MCP](explanation/decisions/0009-cli-mcp-client.md)
  - [0010. Portability](explanation/decisions/0010-portability.md)
  - [0011. WebAssembly components are frozen](explanation/decisions/0011-wasm-frozen.md)
  - [0012. Agents use their provider's native tools and home files](explanation/decisions/0012-native-tools-and-home-files.md)
  - [0013. The agent pool keeps one slot for your threads](explanation/decisions/0013-kept-agent-slot.md)
  - [0014. Live tests use the owner's subscriptions, by hand only](explanation/decisions/0014-live-tests.md)
  - [0016. Services and gateway](explanation/decisions/0016-services-and-gateway.md)
  - [0017. The browser extension](explanation/decisions/0017-browser-extension.md)
  - [0018. The React interface](explanation/decisions/0018-react-interface.md)
