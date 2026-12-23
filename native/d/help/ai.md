---
title: "AI"
subtitle: "Chats about your projects, and the Guide on every screen, in Tools"
---

<!-- tabs -->
<!-- tab: Opening It -->

- **Opening it**: Tools' **AI** tab, or **{key:ai.guide}** anywhere (again closes Tools), shows it beside the page, as Terminals and the other tools are. On its left are its tabs: the **Guide** first, which always stays, then a tab for each chat you have open. On its right is **Running**, every chat answering now. **One at a Time** shows only the left side or the right, with a bar to switch between them; **Show Both** puts them side by side again, and the bar between them can be dragged.
- **The Guide** follows the screen shown: switch screens and it offers that screen's actions, and keeps each screen's conversation until you open another project. It needs a project open.
- **Setting it up**: Both write with your AI providers. In Settings' **AI** tab, add a provider and its models, then turn on **AI Chats** and **AI Guide** under **Use AI For**. Until then each says what's missing. Each one's default model and its own instructions are chosen there too, as for every other use of AI.

<!-- tab: Chats -->

- **A new chat**: **New Chat** asks for its name ("Chat 1" and so on when left empty), its model, its project (the open one at first, or any other of Task Proxy's projects), and its **Permissions**: **Ask First** or **Auto**. **Start Chat** opens it as a tab. A chat's tab names its project too when it isn't the one open.
- **Which tabs show**: **Tabs for** chooses **This Project**, the open project's chats only, or **All Projects**, every chat open (the Guide always shows). The choice is kept. Opening another project's chat from Running chooses All Projects, so its tab shows.
- **Its tabs**: The chats open, and the one shown, are there again after Task Proxy restarts. Drag a tab to put it in another place. Right-click a tab, or press Shift+F10 or the menu key on it, for **Rename**, **Close** and **Delete** (asked first; it can't be undone). A closed chat is kept: under Running, **Chats in** the open project lists those not open, newest first, and clicking one opens it again. A chat that can't be deleted says why and keeps its tab, to try again.
- **Writing to it**: Type in the field at the bottom and choose **Send**. Enter starts a new line and never sends. Replies show as markdown, written as they come. Under each reply is the exact model that wrote it, as its provider said, such as claude-opus-5-5, or that the provider didn't say.
- **Pictures and files**: Drop pictures (PNG, JPEG, GIF or WebP, up to 5 MB) or text files (up to 1 MB) on the chat, or choose **Add Files** to pick files of the chat's project: its files open in a dialog as the Files page shows them, where you click each file you want (or find it by name), then **Add**. Each shows by the field until it's sent; its **×** takes it off. Other kinds of files are refused when you send, saying why, and your message and files stay in the field to change and send again.
- **Working in the project**: In a trusted project, a chat can list, read and search the project's files and see its newest commits. Before it writes or changes a file, or runs a command, it asks (unless it's in **Auto**): what it would do shows in the chat, with **Deny** at the left and **Allow** at the right, and nothing happens until you choose. It also asks before it reads a file that usually holds secrets, such as `.env` or a private key. Characters that would be hidden in what it asks are written out, such as `\u{200B}`. Commands run in Terminals, in a terminal named after the chat, so you can watch them. Claude Code uses its own tools, asking the same way. In a project that isn't trusted, a chat only talks: it sees what you give it and says what to change. With Task Proxy's tools, a file is named by where it really is, with links followed, and git's own files are never written.
- **Auto**: **Permissions** by the field, or in **New Chat**, chooses whether the chat asks. **Ask First**, the default, asks before each change and command. **Auto** carries on without asking about each step, and still asks when something isn't clearly safe and part of what you asked for, saying why. It can be switched at any time, also while the chat answers, and each chat keeps its own. What Auto let through shows in the chat as "Allowed by Auto". Claude Code confirms leaving Auto itself: until it does, the chat says it may still act without asking, and if it doesn't within 10 seconds, it's ended. A switch shows once it's kept; until then, the field says what it's switching to.
  - **Claude Code with its own tools** uses Claude Code's own auto mode, which checks its actions itself. Something it blocks may show as a failed tool in the reply, rather than ask you. Where auto mode isn't available, for the model or because an organization turned it off, the chat says so and goes back to **Ask First**.
  - **Every other model**, and Claude Code with Task Proxy's tools: ordinary files in the project are written without asking. Commands, and files whose name or folder starts with a dot, such as `.github`, are first checked by the chat's model on its own, from your messages and what the chat did so far, which uses a little more of that model each time. Git's own files, `.env` files and key files always ask. When the check fails or isn't clear, you're asked.
  - **It can be wrong**: Auto lowers the risk, it doesn't remove it. Use it where a mistake can be undone, such as a project with its work committed.
- **Stopping**: While a chat answers, **Send** is **Stop**. Running lists every chat answering, in any project and whichever tab shows, with its project, model, what it's doing and for how long; its **Stop** stops it there, and clicking its name opens it. A command the chat is running ends with it, and nothing after it runs. A stopped reply keeps what was written, saying "Stopped." Closing Task Proxy stops every chat. Claude Code is ended, saying so, when it doesn't start or says nothing for longer than its model's time limit (Settings' AI tab, **Limits per model**). The time it waits for your answer isn't counted, and one of its own tools, such as a long build, may take up to an hour.
- **A reply cut short**: When a provider's reply ends before it's finished, or asks for something in a way that can't be read, nothing it asked for is run and the chat says so. Send the message again.
- **Another model**: The **Model** list by the field changes the chat's model at any time. The next message goes to that model with the whole chat so far.
- **What is sent**: Your messages, what you attach, and what the chat reads in the project go to the chat's provider. Every secret value Task Proxy knows is masked in what Task Proxy sends: your messages, what you attach, and what its own tools read and run. Claude Code is different: it reads files and runs commands with its own tools, which Task Proxy never sees, so what it reads, such as a .env file or a key kept in the project, isn't masked and is sent to Anthropic. It's never given the project's variables. To have everything masked, set **Tools in chats** to **Task Proxy's** on the Claude Code card in Tools' Settings, AI: Claude Code then works with Task Proxy's tools only. Chats are kept on this computer, encrypted.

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

- **Asking**: Type a question and choose **Ask**. Enter starts a new line and never asks. It's sent with where you are: the screen's name and its help, the open project's name, and on a project's page, the page itself, with every secret value masked.
- **Answers**: Shown as markdown. A link to one of Task Proxy's screens (such as Setup or Services) goes there when clicked; a web link opens in the browser.
- **Follow-ups**: Each screen keeps its own conversation, sent with the next question, so you can ask on, whether or not the tab stays open. **Start Over** clears it; opening another project lets every conversation go.

<!-- /tabs -->
