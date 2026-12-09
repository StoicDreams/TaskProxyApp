---
title: "Tasks"
subtitle: "Planned work for Task Proxy"
---

# Planned Tasks

<!-- segment -->

Here is the current planned work for Task Proxy. As work from this list is completed take it off the list; when it still needs checking by hand or a step only Erik can take, move it to the [Review](/d3a69b84-c943-4ee8-a892-dc29851dc1a8) page.

<!-- segment -->

## Tasks: a built-in task system

A Tasks page that replaces each project's Feature Ideas, Tasks and Review pages, using the concepts of Task Story (taskstory.com) and Continuous Agile Software Engineering (CASE). Decided with Erik on 2026-12-08.

**Today:** many projects have their own Feature Ideas, Tasks and Review pages, each a long markdown page edited by hand. Moving an item between them is cutting and pasting, there's no way to see every project's work together, and nothing links an idea to the work that answered it.

**Renaming the Task Manager first:** the Tools tab that lists the computer's processes becomes **Processes** (id `processes`, `Panel::Processes`; today `("tasks", "Task Manager", ...)` in `shell.rs`' `TOOLS`), so "Tasks" means only this. Its saved settings (`app-task-manager`), help, website loops and tests follow, and an old saved Tools choice of `tasks` opens Processes. The Services page (project services) keeps its name.

**The Tasks page:** a full page at `/tasks` (`NativePage::Tasks`) in the navigation, not a Tools panel.

- **Item types** (Task Story's, without its Project type, since a Task Proxy project already is one):
  - **Features:** what the software does, kept up to date as solutions build them.
  - **Problems:** in place of the Feature Ideas page, described from the user's side, never as the fix.
  - **Solutions:** in place of the Tasks and Review pages, each linked to its problem.
  - **Tasks:** small pieces of personal work.
  - **Stories:** the read-only record of a solved problem (below).
- **Fields, as tabs for editing:**
  - Features and Problems: **Summary, Who, What, Where, When, Why, How**, each tab showing its question as Task Story does ("Who is having this problem?" ... "How can this problem be replicated?").
  - Solutions: Summary, Investigation, Testing and Notes, as in Task Story. Tasks: Summary and Notes.
  - Each is markdown, and **none is required**: only a name is needed to save.
  - A **Details** view, not editable, shows every field that has content together in one read, with each field's heading, and leaves out empty ones. It's what an item opens on.
- **Tags in place of states,** as in Task Story:
  - Every item has its own tag from its name (`problem:remote-connections-account`), and links to others only by tags (`feature:`, `problem:`, `solution:`, `person:`).
  - **Status tags:** Concept, Planned, In Progress, QA Ready, In Review, Done, Cancelled. An item has at most one: setting one removes any other status tag.
  - **Other quick tags:** set per project (by default `bug` and `blocked`), so a person or team adds the ones that matter to them; kept in the project's `.taskproxy/` with its items. Computer items have their own set.
  - Both shown as toggle chips on each item and on the dashboard, a click away.
- **Ownership:** an optional `person:` tag, as in Task Story, with no rule enforcing it.
- **Review:** an agent (Claude) moves finished work to In Review, with what to check, as it moves work to the Review page now. Only a person sets Done.
- **Stories:** once every solution tagged with a problem is Done or Cancelled, the problem can be published: a dialog shows the problem and its solutions, each marked Implemented or Dropped, with a preview. Publishing writes one story file holding the problem, the implemented solutions and the dropped ones, and removes the problem's and solutions' files; git history keeps them. Stories can't be edited.
- **The dashboard,** where the page opens:
  - every Feature, Problem, Solution and Task in one list, with **tag toggles** deciding what shows: by type, by status tag, by quick tag and by any tag typed;
  - the toggles chosen kept per project, as tabs are;
  - drag and drop sets the order, which is the priority;
  - a new item made while the dashboard is filtered gets the filter's tags, so a solution made while looking at a problem is linked to it;
  - the chosen item opened beside the list, on its Details view, with its edit tabs, its tags, and links to its problem, solutions and feature (each list entry shows them too: a problem's solution count, a solution's problem);
  - a view across every saved project and the computer's items, as Git Across Repos lists projects;
  - Stories listed apart, searchable.
- **Where items are kept:**
  - **Project items:** one file per item in the project's `.taskproxy/data/`, committed with the project.
  - **Computer items** (not in any project, of any type): in the app-local data folder, encrypted as the other `.enc` files are.
- **The store, our own** (not SurrealDB, Erik 2026-12-08): a small crate of its own.
  - Each item is a markdown file with front matter (type, name, tags, order, dates) and a `##` section per field that has content, so it reads well in any viewer and in a pull request, and git merges items one by one.
  - Ids that two people on two branches never both pick (a random id in the file name, not a counter).
  - The order is a sort key between the item's neighbours, so moving an item changes only its file.
  - A project's items are read into memory when it opens, with an index of types, tags and links; only a changed item's file is written.
  - Files changed underneath by a pull or checkout are read again through the project watcher (`project_watch.rs`), as pages and navigation are; a file changed on disk while being edited is shown as a conflict, never overwritten.
  - The format is documented on a Task Proxy page, so Claude and other agents can read and change items in a repository without the app.
- **Synced between your computers:** computer items sync when signed in and connected to your other computers, as synced variables do: directly between the computers, never through a server, with a change made on both at once shown as a conflict to choose from. Project items need no sync, since git carries them.
- **Remote:** browsers and other computers read items at View level and change them at Work level, as Remote Connections gives them.
- **Moving the pages over:** an import reads a project's Feature Ideas, Tasks and Review pages, turns each `##`/`###` section into a Problem or a Solution (Review sections as solutions tagged In Review, Feature Ideas as Problems tagged Concept), with AI suggesting each solution's problem, and shows the result to check before saving. The old pages are kept until Erik deletes them.
  - **This project first,** during development. Erik's other projects move over only after this feature is fully deployed.
  - Once this project has moved over, Claude's notes change to put finished work In Review on the Tasks page instead of the Review page.
- **Later, not in this task:** a Task Story plugin, treated like the other project management tools (Jira, Azure DevOps).
- **Website:** a loop of the dashboard and publishing a story, in `record.rs`.
- **Tests:** the store reads and writes items, keeps ids unique, changes only the moved item's file when reordering, and follows files changed on disk; a status tag replaces another; quick tags per project; the dashboard's toggles show and hide what they should; a new item gets the filter's tags; publishing a story writes it and removes its problem and solutions; the import's result for this project's pages; computer items sync between two computers over loopback; Processes still opens from an old `tasks` choice.

<!-- segment -->

# Features

Ideas moved from the [Feature Ideas](/8b060e60-6e3c-49ef-b5bd-94af4cbeb387) page on 2026-12-07. The first segment is the team feedback several of them answer.

<!-- segment -->

## Background: a team's feedback (2026-12-04)

A developer on a small team had trouble seeing where Task Proxy fits. Their team already has:

- VS Code with GitLens, Codex, auto-minify and other extensions;
- GitKraken, linked to Azure DevOps, with AI commit messages;
- Azure DevOps for repos, backlog and sprints, and deployment pipelines;
- MobaXterm for terminals;
- a shared OneNote notebook for all system documentation.

The team's rule is "if it ain't critically broken, don't fix it", and it has no time to adopt a new tool all at once. A tool that does what theirs already do gets dismissed. A tool that does one of their jobs **better and in fewer steps** has a case.

The jobs still done by hand, and so the way in:

- checking logs, without working in a terminal;
- keeping documentation up to date;
- linking a commit to a TDX (TeamDynamix) support ticket.

**More about their system (follow-up):**

- It is one large ColdFusion application. Many apps and hundreds of forms share one submission handler, uploads, user access, payments, workflows, emails and reporting.
- An admin generated from the ORM manages every record.
- Logs go to ColdFusion's standard logs (application, exception, mailsent, and others). A newer logging layer tags each entry with the app and form it came from.
- The ColdFusion Performance Monitoring Toolset is set up, but isn't fully adopted, and keeping access to it has been hard.
- Their ideal for logs is reports in the admin, built from the logs, rather than a feed of raw entries. They also want a search that answers whether and when something happened, such as whether an email went to a given person, or everyone who was emailed in a time frame.
- Task Proxy acting as the middleman between the logs and an admin view could help.
- Context switching is their biggest cost. Anything that cuts it is welcome.

**What this means for Task Proxy:** each idea below has to win one job on its own, next to the tools a team already uses, with nothing to move first. Each says how many steps it saves, since that is the case a team member makes for it.

<!-- segment -->

## Logs as reports: what's left

Searches and reports are built (2026-12-07; see the Review page). Still to do:

- **As the middleman for an admin:** the team's admin reading the same `formats.json` and `reports.json` to show the reports on the server.
- **Performance Monitoring Toolset:** a plugin showing its data next to the reports, with its sign-in kept as a secret per project, if its data store can be queried.

<!-- segment -->

## VPN for a project, inside Task Proxy

**Today (Client):** querying the Test and Prod databases at work means turning on the AWS VPN app, which sends the whole computer's traffic through the VPN for a few tasks.

**Idea:** a VPN connection kept with a project, which only Task Proxy's own connections use. A page's SQL query, a log source or a script for that project goes through it. The rest of the computer never does, and nothing changes on the AWS side.

**Why it's possible:**

- Signing in to AWS Client VPN with a username and password in the AWS VPN app is its Active Directory sign-in. AWS supports any standard OpenVPN client for that, so Task Proxy only needs to speak plain OpenVPN. SSO sign-in, which uses a browser and AWS's modified flow, isn't needed here.
- The tunnel runs inside Task Proxy's process with a network stack of its own, as tools like WireGuard's userspace clients do. No network adapter is added, no routes or DNS change, and it needs no admin rights.

**How it would work:**

- **Setting it up:**
  - Import the `.ovpn` profile the AWS VPN app uses, kept encrypted as a secret of the project, since it holds certificates.
  - The username is saved with the project. The password is saved as a secret or asked each time. A one-time code is asked if the VPN requires one.
- **Connecting:** the VPN connects when something needs it, such as running a query, and disconnects after a while unused or with a button. The project shows whether it's connected and for how long. AWS ends sessions after a set time, and Task Proxy says so and reconnects when asked.
- **Using it:**
  - Task Proxy's own connections, such as database queries in pages, the logs view and HTTP request blocks, go through the tunnel.
  - **Port forwards:** an address such as `127.0.0.1:15432` that leads to a database through the tunnel. Other tools, such as a SQL editor or a script's `psql`, can use the VPN this way without turning it on for the whole computer.
  - **DNS:** private host names are looked up through the VPN's DNS server, inside the tunnel only.

**Building it (Rust, in `services`):**

- **The OpenVPN client:**
  - a TLS control channel (`rustls`) over UDP or TCP;
  - the username and password sent there;
  - the options the server pushes (address, routes, DNS, cipher);
  - an AES-256-GCM data channel;
  - keys renegotiated as the server asks.

  I don't know of a mature Rust OpenVPN client to use, so it would be written here. Only the options AWS Client VPN uses are needed.
- **The network stack:** `smoltcp` turns the tunnel's packets into TCP connections that the database drivers and port forwards use.
- **Tests:** run against a real OpenVPN server in a container in CI, plus protocol tests over in-memory pipes, as the language server client's tests do.

**Things to check first:**

- Whether the company allows connecting with a client other than the AWS VPN app. Some security policies require the official client.
- Which options the `.ovpn` profile uses (`tls-crypt`, cipher, protocol), which sets how much of OpenVPN has to be built.

**Steps saved:** turning the VPN on, doing the task, and remembering to turn it off become running the query. Nothing else on the computer is slowed or rerouted.
