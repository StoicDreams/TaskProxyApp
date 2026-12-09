---
title: "Feature Ideas"
subtitle: ""
---

This page is for documenting ideas for potential Task Proxy features. This can include both completely new features as well as modifications to existing features.
When an idea is confirmed for development and implementation then it should be moved to the Tasks page.

<!-- segment -->

### Next group: day-to-day development (2026-12-07)

<!-- segment -->

A first set of ideas for the next group, proposed by Claude for Erik to keep, change or drop. Each is aimed at a job a developer does every day that still takes a second tool, a terminal command remembered by hand, or a step that gets skipped. None of them repeats the ideas already moved to the Tasks page.

<!-- segment -->

### Secrets caught before a commit

<!-- segment -->

**Today:** a token pasted into a config file or a test is committed and pushed. It's found later by GitHub's secret scanning, or not at all, and then it has to be revoked and taken out of the history.

**Idea:** the Git Controller checks what's about to be committed for secrets, and stops the commit until each is dealt with.

- **What it looks for:**
  - the project's and global secret variables' own values. Task Proxy already knows them, so it finds them exactly, with no guessing;
  - common token shapes, such as GitHub, AWS, Azure, Stripe and Slack keys, private key blocks, and connection strings with passwords;
  - `.env` files and other files that usually hold secrets, when they aren't ignored.
- **What it shows:** each finding with its file and line, the value masked, and which secret variable it matches.
- **Dealing with it:**
  - replace the value with a `{VARIABLE}` or an environment read, with the line drafted;
  - add the file to `.gitignore`;
  - mark it as not a secret, kept in `.taskproxy/` so the team isn't asked again.
- **Already pushed:** a check of the branch's history for the same values, with the steps to remove one.

**Steps saved:** a leaked key, its revoking, and a history rewrite become a warning before the commit.

**Builds on:** secret variables (`secrets.rs`), the commit queue's checks before a commit, and Git Across Repos for checking every project at once.

<!-- segment -->

### Tests in one list

<!-- segment -->

**Today:** each project's tests run from a terminal with a command and a name filter typed by hand (`cargo test name`, `dotnet test --filter`, `npx vitest -t`, Pester's `-Name`). Finding which test failed and where means scrolling the output.

**Idea:** a Tests tool that lists a project's tests and runs any of them with a click.

- **Finding them:** from the project's test frameworks: Cargo, .NET, Vitest, Playwright, Pester and pytest to start, each read with the framework's own list command.
- **The list:** a tree by file, module and test, with each test's last result and time, and a search.
- **Running:**
  - one test, a file, the tests changed since the last commit, or the ones that failed last time;
  - output in the Terminal Manager, with each failure's message and the line it points to, opened in Files with a click;
  - a test's history across runs, so one that passes and fails without a change shows as flaky, to be fixed.
- **Watching:** the tests for a file run again when it's saved, if asked.

**Steps saved:** remembering the command and the filter, then searching the output, become clicking the test.

**Builds on:** runs and the Terminal Manager, Files for opening the line, the language packs' install steps for each framework, and Scripts that run on their own.

<!-- segment -->

### Worktrees

<!-- segment -->

**Today:** an urgent fix while in the middle of a change means stashing or a half-done commit, switching branches, rebuilding, then switching back and hoping the stash applies.

**Idea:** git worktrees managed by the Git Controller, so each task gets a folder of its own and switching is instant.

- **Making one:** from a branch, a new branch, a pull request or a ticket, placed beside the project with a name from the branch.
- **Using one:**
  - each worktree is a tab in the Git Controller and the project picker, with its branch, its changes and its CI state;
  - Files, Terminals and scripts run in the worktree chosen;
  - the project's setup steps (installing packages, copying an untracked `.env`) run in a new worktree, if asked.
- **Cleaning up:** a worktree whose branch was merged is offered for removal, kept if it has changes.

**Steps saved:** stashing, switching, rebuilding and switching back become choosing the other worktree. Coding agents in the Agent manager task can use the same worktrees.

**Builds on:** the Git Controller (libgit2 supports worktrees), Git Across Repos' project list, and Setup checks.

<!-- segment -->

### Search across projects

<!-- segment -->

**Today:** finding every place a shared function, a setting or an old API address is used across a team's repositories means opening each one, or a separate code search service.

**Idea:** Files' search, run across many saved projects at once.

- **Choosing where:** all projects, a group from Git Across Repos, or picked ones, with file patterns to include or leave out.
- **Searching:** text or a regular expression, matching case or whole words, ignored files left out as Files' search does.
- **Results:** grouped by project and file, each line opened in that project's Files with a click.
- **Replacing:** a replacement previewed as a diff in each project, applied to the ones chosen, then committed and pushed through Git Across Repos with one message.

**Steps saved:** a change across ten repositories becomes one search, one replace and one commit.

**Builds on:** `explorer.rs`' search and its limits, and Git Across Repos (`across_repos.rs`).

<!-- segment -->

### Finding the commit that broke it

<!-- segment -->

**Today:** `git bisect` is rarely used because its steps are hard to remember, so a regression is found by reading commits one by one.

**Idea:** a guided bisect in the Git Controller.

- **Starting:** choose a commit that worked (a tag, a release, or one from the history) and the one that doesn't.
- **Checking each commit:**
  - by hand, with Works and Broken buttons and the commit's message and changes shown;
  - or with a script or test from the project, run for each commit on its own, with its exit code deciding.
- **The answer:** the first broken commit, its diff, its author and the tickets it names, with a button to start a fix branch from it.
- **Safety:** done in a worktree of its own, so the project's own changes and branch are never touched.

**Steps saved:** reading commits one by one becomes a few clicks, or none when a test can decide.

**Builds on:** the Git Controller's history and diffs, Tests in one list, Worktrees, and runs.

<!-- segment -->

### Release notes from commits

<!-- segment -->

**Today:** release notes and changelogs are written by hand from the commit log, or skipped.

**Idea:** a draft of a release's notes from what changed since the last release.

- **What it reads:** the commits since the last tag, the tickets and pull requests they name, and the project's commit format (Task Proxy's own `Feature:`/`Bug:`/`Doc:` lines, or Conventional Commits).
- **The draft:** grouped into features, fixes and other changes, written for people using the software rather than its developers, by AI or straight from the commit lines.
- **Where it goes:**
  - a `CHANGELOG.md` section, a GitHub or GitLab release, or a page;
  - edited before it's saved;
  - a tag made with it, if asked.

**Steps saved:** a release's notes take a review instead of an afternoon.

**Builds on:** the Git Controller's history, AI drafts, and the GitHub plugin's and GitLab plugin's releases.

<!-- segment -->

### Catching webhooks while developing

<!-- segment -->

**Today:** testing a webhook from GitHub, Stripe or a payment provider means a tunnel service, a public address that changes each time, and reading the request in the dev server's logs.

**Idea:** a Webhooks tool that catches requests, shows them, and sends them on to the local dev server.

- **Catching:** a local address for each project, and through a relay with a fixed public address when the sender must reach this computer from the internet.
- **Showing:** each request's method, headers and body, formatted as JSON or form data, with its signature checked against the secret kept for that sender.
- **Sending on:** forwarded to the dev server as it arrives, and sent again with a button after a code change, with the response shown beside it.
- **Saving:** a request saved as a Requests in pages block, so it becomes a test anyone on the team can run.

**Steps saved:** no tunnel to start and no event to trigger again in another service for each try.

**Builds on:** Requests in pages, secret variables, and Project services for the dev server's address. The relay is a service of its own, which needs care about what it may receive and keep.

<!-- segment -->

### Who knows this code

<!-- segment -->

**Today:** asking about a part of the code means guessing who wrote it, or reading `git blame` line by line.

**Idea:** a view of who has worked on a file or folder, and how recently.

- **For a file or folder:** the people who changed it most, weighted towards recent changes, with their last change's date and message.
- **For a line:** blame in Files' margin, with the commit's message and its ticket on hover, and the line's earlier versions a click away.
- **For a pull request:** the people who know the files it changes, suggested as reviewers.
- **Code owners:** a `CODEOWNERS` file read and checked, with files that nobody owns listed.

**Steps saved:** knowing who to ask, and why a line is the way it is, without leaving Files.

**Builds on:** the Git Controller's history (libgit2's blame), Files' editor margin, and the GitHub and GitLab plugins.

<!-- segment -->

### Standup and status drafts

<!-- segment -->

**Today:** a standup or weekly status means remembering what was done, looking through commits, tickets and pull requests, and writing it up.

**Idea:** a draft of what was done, from what Task Proxy already saw.

- **What it reads:** commits across every project for the time chosen, tickets moved or commented on, pull requests opened, reviewed or merged, and time logged.
- **The draft:** yesterday, today's plan from the tickets assigned, and anything blocked, written short by AI and edited before it's sent.
- **Where it goes:** copied, or sent through a Notifications plugin to the team's channel.

**Steps saved:** a few minutes each morning, and nothing forgotten in a weekly status.

**Builds on:** Git Across Repos' commits, the ticket plugins, Time on tickets, AI drafts, and Notifications plugins.

<!-- segment -->

### Command history and snippets

<!-- segment -->

**Today:** a long command that worked last week is found by scrolling shell history on one computer, if it's still there.

**Idea:** every command typed in Task Proxy's terminals kept per project and searchable, with the useful ones saved as snippets.

- **History:** each command with when it ran, its folder and its exit code, searched by text, with Run again and Copy.
- **Snippets:** a command saved with a name and `{VARIABLES}` for its changing parts, filled in from a small form when run.
- **Sharing:** snippets kept in `.taskproxy/` with the project, or turned into a page's script block or a favorite in one step.
- **Secrets:** secret values are masked in history and never saved, as run output is for browsers.

**Steps saved:** the command that worked is found by searching for it, and the next teammate doesn't have to work it out again.

**Builds on:** the Terminal Manager, favorite scripts, page scripts, and secret masking (`secrets.rs`). Synced variables' direct sync could carry history between a person's computers.

<!-- segment -->

## Documentation that stays current

**Waiting (2026-12-08):** both need a Microsoft Entra app registration for the Graph sign-in, which Erik is registering. Back to the Tasks page once its client id is in.

**Today:** system docs are in a shared OneNote notebook. They drift from the code, and their commands are copied into a terminal by hand.

**Ideas:**

- **Import from OneNote:** bring a notebook section in as pages through Microsoft Graph, keeping headings, lists, tables and images, the way markdown files are imported now.
- **Runnable docs:** a command in a doc is a block with a Run button, filled from the project's variables. Nothing is copied into a terminal, and a doc that stops working gets noticed.
- **Docs that say when they're stale:** after a commit, AI reads the diff and lists the pages that may need updating, with a suggested edit for each. (Built: a page naming files changed since it was is flagged, 2026-12-07; **Suggest an Edit** drafts its update from their diff, and **It's Still Right** clears it, 2026-12-08. See the Review page.)
- **Docs that are kept with the code:** pages are committed with the repo, so a doc change can be reviewed in the same pull request as the code it describes.

**Steps saved:** updating docs stops being a separate task to remember. It is suggested at the moment the change is made.

**Builds on:** page import, page scripts, and AI drafts. Pages stay readable outside Task Proxy, as the Native UI Plan decides, so the team doesn't have to rely on Task Proxy to read them.


**Question:** would it be possible to have a syncing feature, where a user could import a OneNote notebook section is as pages, and as those pages are updated in Task Proxy resync those changes back to OneNote, as well as keep any changes in OneNote syncing back to Task Proxy pages?

**Answer (Claude):** yes, with limits. Microsoft Graph's OneNote API can read a page as HTML, create pages, and change parts of a page by the ids it gives each element. Pages carry a last-modified time.

- **Finding changes:** OneNote has no change notifications in Graph, so Task Proxy would check each linked section for pages modified since the last sync, every few minutes or on demand.
- **Writing back:** each Task Proxy segment would be linked to the OneNote elements it came from. Only the elements that changed get replaced, so OneNote's own layout and anything Task Proxy can't show is kept. A whole page is never rewritten.
- **Both sides changed:** an edit on one side since the last sync is copied to the other. When both sides changed the same part, nothing is overwritten. The page shows both versions and asks which to keep, as the Git Controller does with conflicts.
- **What doesn't round-trip:** ink, drawings, freely placed text boxes, embedded files and some table layouts. These would show as read-only parts, with a link to them in OneNote.
- **Sign-in:** each user signs in with their Microsoft account (a delegated sign-in), since Graph no longer lets apps read OneNote by themselves.
- **Where it lives:** a OneNote plugin, so it ships and updates apart from the app. The plugin spec would need a way for a plugin to read and write a project's pages.

<!-- segment -->

## Notifications: what's left

**Waiting (2026-12-08):** both need a Microsoft Entra app registration for the Graph sign-in, which Erik is registering. Back to the Tasks page once its client id is in.

Team Notifications through a channel's incoming webhook are built (2026-12-07; see the Review page). Still to do:

- **Sign-ins rather than webhooks:** a plugin for a service where a webhook isn't enough (a person rather than a channel, Teams through Microsoft Graph).
