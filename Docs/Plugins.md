# Plugins

Plugins add integrations, such as Jira, as WebAssembly that users install. Their source and SDK are in [TaskProxyPlugins](https://github.com/StoicDreams/TaskProxyPlugins).

## How they run

- **Runtime:** `services/src/plugins/runtime.rs` runs each plugin with Extism, without WASI and without Extism's own HTTP or file access. A call gets 30 seconds of WebAssembly time and 64 MB of memory, and a fresh instance from a compiled copy no other call is using (a copy is compiled again only when every one is in use, since stopping a call interrupts its copy's engine). The time is kept by the call's `Budget`, not Extism's timeout, so waiting on HTTP or the AI model doesn't count; but a call stops after 5 minutes in all, waits included (`MOST_CALL`), and asks nothing more once past it.
- **Host calls:** a plugin's only way out is the `taskproxy_host` import, which takes one JSON request (`var`, `storeGet`, `storeSet`, `projectFileRead`, `projectFileWrite`, `currentBranch`, `now`, `http`, `hostInfo`, `gitRemotes`, `aiWrite`). `CallContext::handle` checks each against the plugin's `plugin.json`:
  - HTTPS only, to a server the user named in a server variable (spec 0.1.7: `"server": true`, never secret; its host and the port it names, `manifest::server_of`), or on port 443 to the declared hosts (`*.example.com` means subdomains; names only, never IP addresses), at most 10 MB back, and no redirects unless a `GET` asks to follow them (`redirect: "follow"`): at most 5, HTTPS only, never to this computer or its network (`public_address`: loopback, private and link-local addresses, `localhost`, single-label and `.local`/`.internal`-style names), its headers sent only to the host it named (`send_following`). A plugin can't set `Host` or the connection's other own headers.
  - Only declared variables, looked up as a project variable, then the plugin's own settings (never a global one). A plugin can't declare app state (`app-`, `session-`, a project's own `_` keys such as `_environments`) or the Git tokens.
  - Project files only under `.taskproxy/plugins/<id>/`.
  - `currentBranch`, `createBranch`, `remotes` (`gitRemotes`: the project's repos, the selected one, branches, and remotes without user names or passwords) and `commitMessage` only when declared.
  - `aiWrite` only with `"ai": ["write"]`, and only while Plugins is on in Settings' AI, Use AI For; it writes with the model and instructions set for Plugins there (`ai::plugin_write`).
- **Exports:** `render` draws a page, `action` answers a click or form, `branch_info` returns a card for the Git Controller when the plugin contributes `gitBranchInfo`, `file_notes` returns notes beside a file's diff there when it contributes `gitFileNotes` (`plugin_file_notes`; actions from them come to `action` as from the page `gitFileNotes`), `open_pull` opens a pull request from a repo's branch when it contributes `pullRequests` (spec 0.1.5; `open_pull_in`, called by Git Across Repos in each chosen project, which need not be the open one, with that project's sign-in, values and repo), `tickets` lists the user's open tickets and `ticket_commit` notes a pushed commit on one (and moves it where the user chose, one of `ticket_moves`' answers) when it contributes `tickets` (spec 0.1.6; `plugin_tickets` for the Git Controller's ticket picker, `ticket_commit_in` from the commit queue once a commit made for tickets is synced), `ticket_comment` adds an agent's comment to a ticket (spec 0.1.7, `ticket_comment_in`), `create_release` makes a release with the notes written in the Git Controller's Release tab when it contributes `releases` (spec 0.1.7, `create_release_in`, sent only when the user saves the release with that plugin chosen), `log_sources` lists the logs it reads from its service and `log_lines` gives a log's new lines from a cursor when it contributes `logSources` (spec 0.1.7, `plugin_log_sources`, `log_lines_in`; a Logs source of kind `plugin`, followed and indexed every few seconds, read only once the project is trusted), and `notifications` and `notification_read` feed the Alerts panel when it contributes `notifications`.
- **Pages from selected text:** pages with `fromText` are offered in the menu of text selected in Terminals, opened with the selection (at most 64 KB) as `text` (`TextPage` in `native/src/plugin_page.rs`).
- **Notifications:** the app (`native/src/notifications.rs`) asks every two minutes and when the project or a plugin changes. New ones pop up, those found at startup only join the list, ones no longer listed are removed, and closing one calls `notification_read`. They show in the Alerts tool.
- **Screens:** plugins return UI as data, which the app draws itself (`native/src/plugin_page.rs`). Text is drawn as text, never markup, and markdown is drawn by the app's own reader, with images only from the node's own `data:` URIs. An unknown node type shows a placeholder, so newer plugins still work.
- **Host actions:** opening a URL, creating a branch, adding a line to the selected repo's commit message (`git.commitMessage`, which the Git Controller follows through `data-changed`), copying, and opening the plugin's settings run in Task Proxy, only after the user clicks the button that names them.

## Installing

- **Where:** plugins install per user in the app data folder, as `plugins/<id>/<version>/{plugin.json, plugin.wasm}`, with `plugins/plugins.json` listing which are installed and turned on (`registry.rs`). Opening a project never installs one.
- **Catalog:** `https://cdn.myfi.ws/apps/task-proxy/plugins/catalog.json` lists published plugins (`catalog.rs`). Both files are signed with the app's update key, checked against the updater's public key (`UPDATE_KEY` in `services/src/services/self_update.rs`), and the signed manifest must ask for exactly the permissions the catalog shows.
- **From a folder:** for plugins a user builds, unsigned, after a warning, and only the `plugin.json` the user was shown (`install_folder_seen`). It never replaces a signed plugin of the same id, which would hand it that plugin's sign-ins and data: the signed one is removed first.
- **Settings, per project:** a plugin's declared variables are entered in Tools' Plugins tab (`native/src/plugins.rs`) and saved encrypted in `plugin-<id>-settings.enc`, apart from Task Proxy's variables, so project pages and scripts cannot read them. Secret values never return to the window. Each set of values is a sign-in, and each project uses one or none (`plugins/settings.rs`), so switching projects never reaches another project's account. Projects can share a sign-in. A file from before this was one set of values, which became a sign-in for the project open when it was first read.
- **Every plugin is set up per project, and shows only where it is.** A project is set up for a plugin when it has every declared variable, from its sign-in or its own project variables (never global ones, which would reach every project), or, for a plugin that declares none, when it was turned on for that project in the Plugins drawer (`plugin_use_in_project`, kept in the same settings file). `plugin_list` reports this as `configured`. A plugin that is not set up has no nav entry at all in that project, its branch cards and notifications are skipped, and `run` refuses its calls; its pages show the setup instead. Setting a project up happens only in the Plugins drawer, whose card opens on the setup while the project is not set up. Keep this rule for every new plugin: nothing appears in a project that was not given access to it or did not turn it on.
- **Storage:** what a plugin saves is in `plugin-<id>.enc`, kept per project (`StoreFile`: each project's values by project id, so a token a plugin copied into its storage in one project is never seen in another; a file from before keeps its values as `before`, where each project starts until it saves its own). Removing a plugin deletes both files.

## In the UI

- **Routes:** `/plugin/<id>/<page>?params`, drawn by `native/src/plugin_page.rs`.
- **Nav:** enabled plugins' pages show in a second nav (`session-plugin-nav`), built by `PluginNav` in `native/src/plugin_page.rs` and never saved to `Navigation.json`. Pages marked `hidden` are left out.
- **Sections and panels:** whether each section, and each panel a `toggle` host action shows, is open is kept in `app-plugin-sections` (panels as `panel:<key>`).
- **Changing values in place:** a `select` node asks the plugin for its choices only when clicked (the result's `options`), and a `clip` node cuts text to 30 characters, with up to 100 in its tooltip. Both open their menus and dialogs from the app's own plugin page (`native/src/plugin_page.rs`).
- **Dialogs:** an action result with `dialog` opens a dialog over the page. Actions inside it answer with `ui` to change it, `refresh` to draw the page behind it again, and `closeDialog` to close it.
- **Mentions:** a text field with `suggest` asks the plugin for people as the user types `@`, and the form also sends `<name>.mentions`, each `@Name` written with its id.
- **Plugins drawer:** the puzzle piece button in Tools opens Tools' Plugins tab (`native/src/plugins.rs`). A plugin's `openSettings` host action opens it on that plugin's settings.

## Spec versions

The contract between Task Proxy and plugins is the plugin spec, versioned on its own, in TaskProxyPlugins' [`spec/`](https://github.com/StoicDreams/TaskProxyPlugins/tree/main/spec) folder. Its README has the versioning rules and the full compatibility tables.

- **What this app supports:** `SPEC_VERSIONS` in `services/src/plugins/spec.rs` lists the newest patch of each spec line this app implements.
- **What each plugin supports:** each manifest lists its spec versions as `spec`, each the lowest patch it needs.
- **How they match:** on a line both list, when this app's patch is at least the plugin's. A manifest with no `spec` and `apiVersion: 1` is spec 0.1.0.
- **When there is no match:** `PluginManifest::validate` refuses the plugin and says which side to update.
- **The catalog:** `catalog.rs` offers the newest listed version this app can run, from each entry and its older `versions`, and skips entries it cannot read.

| Task Proxy | Spec versions |
|---|---|
| 0.1.115 to 0.1.117 | An early form of 0.1.0, as `apiVersion: 1` |
| 0.1.118 to 0.1.121 | 0.1.0, as `apiVersion: 1`, without reading `spec` |
| The first release after 0.1.121 | 0.1.2 |
| Later releases before 0.4 | 0.1.3 |
| 0.4.0 | 0.1.4 |
| Later releases | 0.1.7 |

To change what plugins can do:

1. **Change the spec first,** following its README's "Changing the spec".
2. **Implement it here:**
   - `runtime.rs` for host calls
   - `native/src/plugin_page.rs` for nodes and results
   - `plugin_host_action` in `commands.rs` for host actions
   - `manifest.rs` for permissions
3. **Raise the patch** in `SPEC_VERSIONS` only once this app does everything that patch describes.
4. **Record it:** add a row to the table above and to the spec README's.

A new spec line is added beside the old one, which stays supported for as long as plugins need it.

## Theme packages

Theme packages add themes to the Theme tool, in new categories or Task Proxy's own. They're data, not WebAssembly: a signed `package.json` from the theme catalog (`https://cdn.myfi.ws/apps/task-proxy/themes/catalog.json`), written and checked in TaskProxyPlugins' `themes/` folder, whose README has the format.

- **Service:** `services/src/services/theme_packages.rs` reads the catalog, checks a download's signature and catalog entry, refuses a package whose ids, categories or colours Task Proxy can't use, and keeps installed packages in `themes/` in the app-local data folder (`theme_installed`, `theme_catalog`, and the desktop-only `theme_install`, `theme_remove`). `changes()` counts installs and removals.
- **Native:** `native/src/look.rs`' `Offered` makes each theme with Fabric UI and offers it only when its looks are Fabric UI's and `Theme::unreadable` finds nothing, with the categories packages add after Task Proxy's own. A package's theme is saved as `package.theme` in `session-theme`; one whose package is removed is said in the Theme tool, with the default shown. The Plugins tool's Themes tab is `native/src/theme_packages.rs`.
- **Every project:** unlike plugins, theme packages aren't per project: the theme is the app's.
