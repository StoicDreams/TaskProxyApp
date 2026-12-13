---
title: "AI Guide"
subtitle: "Help from AI on every screen, in Tools"
---

<!-- tabs -->
<!-- tab: Opening It -->

- **Opening it**: Tools' **AI Guide** tab, or **{key:ai.guide}** anywhere (again closes Tools), shows it beside the page, as Terminals and the other tools are, while a project is open. It follows the screen shown: switch screens and it offers that screen's actions, and keeps each screen's conversation until you open another project.
- **Setting it up**: It writes with your AI providers. In Settings' **AI** tab, add a provider and its models, then turn on **AI Guide** under **Use AI For**. Until then the panel says what's missing, with **Open AI Settings**. Its model and its own instructions are chosen there too, as for every other use of AI.

<!-- tab: On This Page -->

- **Guided actions**: Screens that are set up from the project's files offer their own here, each a card with what it does and its button:
  - **Setup**: **Build the requirements from the project**.
  - **Services**: **Suggest the project's services**, from its compose file, `package.json` scripts, Procfile, scripts and config with ports.
  - **Parts**: **Suggest the project's parts**, from its folders, files that route, pages, log formats and scripts.
  - **Triggers**: **Suggest triggers**, from its scripts, CI workflows and services.
  - **Runbooks**: **Draft a Runbook with AI**, the same dialog as the page's own button.
  - **Agents**: **Suggest agents for this project**, from its scripts, log sources, ticket plugins and CI workflows.
  - **Logs**: **Suggest log sources**, from its logging configuration, log files and folders, scripts that write to files, and saved servers.
- **Nothing is saved without you**: What AI proposes shows in a dialog: new and changed ones checked, each with why and, for a changed one, what changes; those listed already are named. Uncheck what you don't want, then **Apply** (at the right) saves only what's checked; **Cancel** (at the left) leaves everything as it was.
- **Save conflicts**: When the screen's file changed after AI proposed (a pull, a teammate, another screen), **Apply** doesn't write over it: the dialog says so. **Reload** (asked first) drops the proposal and the screen reads its file again (ask again for a new one); **Save Anyway** (at the right) applies what's checked over the file.
- **Trusted projects**: The guided actions read the project's files and send them to your provider, so they need the project trusted. Every secret value Task Proxy knows is masked before anything is sent.
- **Other screens** have no guided actions: ask about them instead.

<!-- tab: Ask -->

- **Asking**: Type a question and choose **Ask** (or press Enter). It's sent with where you are: the screen's name and its help, the open project's name, and on a project's page, the page itself, with every secret value masked.
- **Answers**: Shown as markdown. A link to one of Task Proxy's screens (such as Setup or Services) goes there when clicked; a web link opens in the browser.
- **Follow-ups**: Each screen keeps its own conversation, sent with the next question, so you can ask on, whether or not the tab stays open. **Start Over** clears it; opening another project lets every conversation go.

<!-- /tabs -->
