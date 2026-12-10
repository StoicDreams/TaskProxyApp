---
title: "Utilities & Settings"
subtitle: ""
---

<!-- tabs -->
<!-- tab: App Updates -->

- **Where**: Settings' **Application Updates** card, in the quick settings beside the tabs, shows **Current Version**, with **Check for Updates** and **Install Updates**.
- **Checking for Updates**: Click **Check for Updates** to ask for the newest version of Task Proxy and of your installed plugins. It says whether there are any.
- **Installing**: When updates are found, **Install Updates** becomes active. It updates the plugins first, then downloads Task Proxy's update, saves your work and restarts Task Proxy on the new version.
- **Automatic checks**: Turn on **Check for app and plugin updates every 6 hours**, and the Updates icon at the top, left of Save, checks on its own. When it finds updates, the icon changes and shows how many.
- **The Updates icon**: Click it any time to check Task Proxy and your installed plugins. When there are none, an alert says this is the newest. Otherwise a dialog lists them, with Task Proxy's notes: **Install Update** (only Task Proxy) or **Apply Updates** (plugins too) updates the plugins first, then Task Proxy, which restarts. **Cancel** leaves them for later.
- **From elsewhere**: Only this computer updates Task Proxy, so the Updates icon is off on its screens shown on another computer or in a browser.

<!-- tab: Security Key -->

- **What it is**: The key your saved projects, variables and secrets are encrypted with. It's kept in this computer's keychain, so you don't type it each time Task Proxy opens.
- **Changing it**: On Settings' **Security Key** tab, type a key of at least 20 characters, or click **Generate Key** for a random one, then **Save Key**. Keep a copy somewhere safe, such as a password manager.
- **Deleting it**: **Delete Key** asks first, then removes it from the keychain only. Your encrypted data stays, and can be read again once the same key is entered.
- **A different key**: What was saved with another key can't be read with this one. It is set aside, not erased, and comes back if that key is entered again.

<!-- tab: Performance -->

- **What it limits**: Settings' **Performance** card, in the quick settings, limits the scripts Task Proxy runs, in Terminals, from pages, and from favorites, along with everything they start. Scripts opened in a separate terminal window are started by that window, so they are not limited.
- **Priority**: **Normal** runs scripts as any program you start. **Low** runs them below your other programs, so the computer stays responsive. **Lowest** gives them only CPU time nothing else wants.
- **CPU threads**: Keeps scripts to some of the computer's threads. Tools that size themselves to the computer, such as cargo, start fewer jobs. Where the computer can't keep scripts to some threads (macOS), only their priority can be lowered.
- **When it applies**: To scripts started after a change. A script already running keeps the limits it started with.

<!-- tab: AI -->

- **Tabs**: Settings' **AI** tab has its own tabs: **Providers**, **Use AI For**, **Default Models** and **Instructions**.
- **Providers**: Each provider you add is a card. **Add Provider** asks what you want to use: a subscription you already have, through Claude Code, Codex (ChatGPT), GitHub Copilot, Cursor, or Qwen Code; Ollama or LM Studio for free models on this computer; an API key from OpenAI, Anthropic, Google Gemini, Mistral, xAI, DeepSeek, Groq, Cerebras, Together AI, Fireworks AI, or OpenRouter; your company's Azure OpenAI, AWS Bedrock, or Google Vertex AI; a provider on another of your computers; or, for those who know how, another server or command. Each choice shows the steps to set it up, with a button to open each site, and each command it needs shown with a **Run** button that runs it in Terminals, where you can watch it and answer what it asks. Each asks only for what it needs, such as which Claude models to use, whether Claude Code may **Look at the project**, or which computer Ollama runs on. **Choose Something Else** goes back to the choice for a provider not saved yet. A provider's own buttons are at the right of its card: **Refresh Models**, **Test**, and last **Remove Provider**, which asks first and takes it out once you save.
- **Saving**: API keys stay on this computer, encrypted, and are never shown again; **Remove Key** removes one. Changes to providers are kept only once you choose **Save Providers**: until then a warning says they aren't saved, and **Discard Changes** goes back to what is saved. Leaving Settings keeps them until you close Task Proxy.
- **Models**: A server's models are listed once it is saved, and again with **Refresh Models**. Uncheck any you don't want to choose from. Providers whose models are typed in (Azure's deployments, Vertex, a command) have **Add Model** or **Add Deployment**. Every provider's models show together wherever a model is chosen. **Test** checks the provider answers.
- **Limits per model**: How long to wait for each model, and the most characters sent to it at once: larger changes are cut down to fit, and larger reviews are done in parts. Leave one empty to use the limit suggested for that model, shown in it.
- **Ollama**: The Ollama choice links to the **Local Models** tab (**Manage Ollama and Its Models**), where Ollama is installed and started and its models pulled.
- **Use AI For**: Turn on Git commit messages, code reviews, pages, scripts (in Files or Terminals), files (Write with AI in Files), importing markdown files, plugins (plugins that ask AI to write, such as a pull request's description), or Tasks (Import Pages on Tasks, suggesting which problem each solution answers). Each shows a **Write with AI** button, or **Review** or **Suggest with AI**, where it is used. Nothing is sent until you choose it there.
- **Default Models**: Set globally, or for this project, for everything or for each use. Each place you write with AI starts on the most specific one set (the project's model for it, then the project's default, then the global model for it, then the global default), and you can pick another for one request.
- **Instructions**: A tab for the instructions shared by every request, and one for each use, such as commit messages. Each shows the built-in instructions Task Proxy always sends first (on **Shared**, what every request is told about Task Proxy and the project's `.taskproxy` folder: its pages, navigation, variables, and scripts, and how a page's PowerShell blocks run), then a global box, for every project, and one for this project. What you write adds to the built-in instructions, never replaces them. For each tab, this project's box is used in place of the global box when it has text; when it is empty, the global box is used. An empty box adds nothing; the grey text in an empty box is only an example. Edit them here, or from the book button (**Instructions for AI**) beside each Write with AI button.
- **What is sent**: What you are working on, with the instructions: the included files' changes, or the whole project for a project review; the page or script being edited; or the files being imported. Ollama and LM Studio keep it on this computer. The subscription tools, the API providers, and the cloud providers send it to their servers. A provider on another of your computers sends it to that computer, which sends it to its provider. Task Proxy's variables and their values are never sent, but Codex, GitHub Copilot, Cursor, and Qwen Code can read files in the project, as Claude Code can with Look at the project on, and send what they read.

<!-- tab: Local Models -->

- **Ollama**: Settings' **Local Models** tab runs AI drafts on this computer with Ollama, free, with nothing you send leaving it. It has three tabs: **Ollama**, **Installed Models** and **Choose a Model**.
- **The Ollama tab**: Says whether Ollama is installed and running, and its version. Install it, or update it under **Update Ollama**, with the step shown, whose **Run** button runs it in Terminals, then **Check Again**. **Start Ollama** starts it when it's installed but not running. **Open AI Settings** goes to the AI tab.
- **Keep a model loaded**: How long a model stays in memory after its last request, from unloading it at once to keeping it until Ollama stops. Longer answers sooner the next time; shorter frees the memory for other programs. **Loaded now** lists the models in memory, how much they take and how much of it is graphics memory, with **Unload**.
- **Choose a Model**: Models chosen for Task Proxy's jobs, such as commit messages, reviews and page drafts, each saying whether it fits your graphics memory (quick), will run on the CPU (slowly), or is too large for this computer, from its memory and graphics cards. **Pull** downloads one, with its progress and **Cancel**; pulling it again carries on from where it stopped.
- **Installed Models**: Each model pulled, with its family, parameters, quantization, context length and size, and the disk they use together. **Pull Again** gets a model's newest version when there is one, downloading only what changed. **Delete Model** asks first. **Pull by Name**, at the right of **Installed Models**, asks for any model in Ollama's library, or on Hugging Face (as `hf.co/user/model`), and pulls it by its name.
- **Using them**: Add Ollama as a provider on the **AI** tab. Models pulled or deleted here are offered, or not, at once wherever you choose a model, and each one's suggested limits come from its own context length.

<!-- tab: Keymap -->

- **Keymap**: Settings' **Keymap** tab lists every keyboard shortcut in a table: the **Action**, **Where** it works (everywhere, Files, the code editor, another computer's screen), and its **Keys**. Find one by its name or keys, and sort by any column.
- **Changing one**: Click its keys and press the new ones; a second key makes a chord (as {key:editor.foldAll}): press it, or click **Done** for one key. **Cancel** or Escape stops. **Add** gives an action another binding, the cross removes one, and **Reset** puts it back as it was.
- **Already used**: Keys another action has in the same place are said before they're saved: **Swap** gives that action this one's old keys, or **Cancel**. Keys your system keeps, and keys programs in Terminals need (as Ctrl+C), are warned about.
- **Ready-made sets**: Choose **VS Code** or **JetBrains** under **Ready-made set** and **Use This Set** for their keys for what they share with Task Proxy, then change any. **Reset All** asks first, then goes back to Task Proxy's own.
- **Kept for you**: Your keys are kept with Task Proxy, never with a project. **Export** (at the top right) saves them as a file and **Import** beside it reads one, to take them to another computer. Ctrl is Cmd on macOS, so a file from either reads on both. Help, menus and tooltips say your keys as they are now.
- **Synced**: **Sync this keymap with your computers** carries it to your other computers approved for sync (Tools, **Account**, under **Remote Connections**), as synced variables are, once it's switched on there too. A change on any of them reaches the others.

<!-- tab: Team Notifications -->

- **What it does**: Settings' **Team Notifications** tab (shown while a project is open) tells the team's Slack, Microsoft Teams or Discord channel when this project's commits are pushed (with Sync after commit), its scripts fail or finish (a trigger's runs too, named `Trigger: …`), its agents' jobs end, a watched pattern is found in its logs, one of its runbooks is run (Finish Runbook), or a CI pipeline of its repos finishes. It sends from this computer only, once **Send from this computer** is on, so a team isn't told twice.
- **Setting it up**: In the channel, make an incoming webhook and copy its address. Keep it as a secret variable (Variables), then choose the **Service** and that variable under **Webhook address**, and switch on what to send: **Commits pushed**, **Scripts failing**, **Every script finishing**, **Agent jobs ending**, **Watched patterns found in the logs**, **Runbooks run** and **Pipelines finishing**. **Send a Test** checks it.
- **What's sent**: A commit's branch, first line, tickets and link; a script's name, how it ended and its last lines; an agent's name, how its job ended and the start of its result; a runbook's name and how many of its steps were done; a pipeline's service, result and link; the log line a watched pattern found. Under **Messages**, each can be worded the team's way: its fields as `{branch}` or `{message}` (each a button under it that puts it at the end of the message), and any project or global variable as `{NAME}`, with a preview of each; **Save Messages** keeps them. Every secret value Task Proxy knows is masked first.
- **Where it shows**: Only while a project is open, and only on this computer's own window, not its screens shown elsewhere.

<!-- tab: Tray Icon -->

- **Tray Icon**: Turn on **Show Task Proxy in the system tray** in Settings' **Tray Icon** card, in the quick settings. Its menu runs the open project's favorite scripts by name, **Show Task Proxy** brings its window back, and **Quit Task Proxy** closes it.
- **Where it shows**: Windows and Linux desktops with a system tray. On GNOME it needs the AppIndicator extension; Settings says why it can't show when it can't. macOS isn't supported yet.

<!-- tab: Screen Saver -->

- **What it is**: Settings' **Screen Saver** card, in the quick settings, blanks every monitor while you're away. It's made for OLED and HDR screens: dim, nearly all true black, with no bright flashes, and nothing kept in one place, so nothing burns in. It doesn't lock this computer.
- **Choosing one**: **Rainbow Shimmer** is black, with a soft rainbow band gliding across now and then. **Drifting Stars** has a few dim stars drifting, fading in and out. **Drifting Clock** shows the time in dim grey, drifting slowly across the screen. **Pure Black** shows only black, with an OLED screen's pixels all off. The preview shows each, quickened.
- **Starting by itself**: Turn on **Start when this computer is idle**, and choose how long in **Idle for**. Idle means no key, click or mouse move anywhere on this computer. Where the desktop doesn't say how long it has been idle, Task Proxy goes by its own window and says so there.
- **Working on it from elsewhere**: Turn on **Start while another computer or browser has screens open here**, and once nobody has used this computer for 30 seconds while one has, its screens go dark. What's done on its screens from elsewhere keeps working while the saver shows, and doesn't bring this computer's screens back.
- **Start Now**: Starts it at once, as does the moon button at the top, beside Save, from any screen. From another computer or a browser, it starts on this computer's screens.
- **Coming back**: Any key, click, wheel turn or move of the mouse closes it.

<!-- tab: Account -->

- **Where**: Tools, on the **Account** tab. **Sign In** opens StoicDreams.com in your browser and shows a code: approve the sign-in there when it shows the same code (**Copy Link** and **Open the Page** help when the browser didn't open). Signed in, **Your Account** says who Task Proxy is signed in as, with **Sign Out**.
- **What it's for**: Signing in is needed only for Remote Connections, and sends Feedback with your account. Everything else works signed out.

<!-- tab: Remote Connections -->

- **Where**: Remote Connections is in Tools, on the **Account** tab, once you're signed in to your Stoic Dreams account; signed out, it says what it is, with a **Sign In** button. Signing out keeps the browsers and computers you approved for the next sign-in.
- **Turning it on**: **Turn On** lists this computer, by the name you give it (**Save Name** changes it), for your account; **Turn Off** stops it. **While it's on** chooses whether this computer is kept awake so your browsers can reach it (its screen can still turn off). Browsers connect from www.taskproxy.com/remote/, or from Account at the top of www.taskproxy.com once signed in.
- **Browsers**: A new browser waits under **Waiting for Approval** until you **Approve** it here, once its code matches the one on its screen, or **Refuse** it. A refused browser can't ask again for 10 minutes, unless you choose **Allow to Ask Again**. Each browser under **Approved Browsers** has its own level, chosen in **What it may do**: **View** (look at projects, changes, and runs), **Work** (also edit, set variables, and run trusted scripts) or **Commit** (also commit, pull, push, and change branches). **Disconnect** ends its connection, and **Remove** (asked first) means it must be approved again.
- **Activity**: **Show Activity** lists every command a browser sent, without what it sent.
- **Your Computers**: Your other computers running Task Proxy, with Remote Connections on, are listed under **Your Computers** (**Refresh** reads them again). **Connect** asks one to let this computer in: someone at that computer approves it, as a browser, once the code it shows matches the one shown here, and chooses its level. Until then this computer keeps asking, for up to 10 minutes; **Cancel** stops it. Once connected, the card says what that computer lets this one do, and **Open Screen** shows that computer's own Task Proxy here, its Files, Git Controller, Terminals and the rest, working on that computer at that level. While its screen has focus, every key goes to that computer, Tab and Shift+Tab included; press {key:remote.releaseKeys} to give the keys back here, then Tab moves on from it as anywhere else. **Disconnect** ends the connection. When a computer refuses this one, its card says so; most often the two run different versions of Task Proxy, or their clocks differ by more than 2 minutes. When one of its checks refused it, an up-to-date computer says why in its alerts; one refused by someone there says nothing more, and an older release says nothing at all.
- **One way or both ways**: Approving a computer lets it use this one, and gives this one nothing on it. For both to use each other, each approves the other. A computer connected to this one is listed with the approved browsers, with a computer's icon, and can be disconnected or removed as a browser can.
- **Its key**: Task Proxy remembers each computer's key the first time it connects. If it changes, as after Task Proxy is installed again there, it says so and connects only once you choose **Trust New Key**. **Forget** forgets it.
- **Run on**: Once a connected computer has the open project too, found by the project's git remote, page scripts, favorites and saved scripts in Terminals show a **Run on** choice. Chosen, the script runs there from that computer's own copy of the project (a page's script needs the project open there), and its output shows in Terminals here as that computer's name and the terminal's, with Stop sent there.
- **Its AI**: On Settings' **AI** tab, **A provider on another of your computers** writes with one of that computer's providers, such as its Ollama, sending what's being written to that computer. Its keys never leave it.
- **No loops**: A command passed on from computer to computer is refused once it comes back to a computer it passed through, or has passed through more than 3, so computers that use each other can never send it round and round.
- **Sync Variables**: Lists the computers approved to sync variables with this one, with when each last synced. **Approve for Sync** adds one of your computers connected with Remote Connections, either way; approve this computer on that one too. Sync is apart from what a computer may do there: any approved computer may sync, whatever its level, and only computers approved here, never a browser. **Remove from Sync** stops your computers sending it changes, and it keeps what it has until you clear it there. **Sync Now** syncs with every one connected. Which variables sync is chosen in the Variables tool.

<!-- tab: Tools -->

- **Opening Tools**: The toolbox at the top right opens Tools beside the page, with a tab for each tool. Drag its edge to size it.
- **Terminals**: Every script run in the project, its output, and typing into one while it runs ({key:tools.terminals} opens it). Choose a saved script or the **Live Command**, change it and **Run**, **Save** or **Save As**. **Queue** makes a script wait for another running in the project to end, and **Separate Window** runs scripts in a terminal window of their own. **Stop**, **Kill All**, **Clear Output** and **Remove Finished Page Scripts** tidy up.
- **Processes**: Every process you run, read only while it's open, at the pace you choose. Search by name, command, folder, PID or port, filter with presets or your own saved filters, show them as a **Tree**, and sort by any column. The process chosen offers **Stop** and **Force close**, each also **with children** when it started others, and **Copy command**.
- **Variables**: Page, project and global variables, and the project's environments. Its help is in the tool itself.
- **Alerts**: What Task Proxy's screens and your plugins said, newest first. New ones also pop up over the page for a moment.
- **Plugins**: **Installed** (each plugin's state, update, turn on or off, remove, its settings for the open project, and what it can reach), **Available** (the catalog, with Install or Update), and **From a folder**. A plugin shows only in projects set up for it. Its **Languages** tab installs language packs, for Files' completions, hover help and problems.
- **Theme**: A tab for each kind of theme, with its light and dark themes as tiles. The theme chosen is used everywhere at once. **Adjust colors** changes any of the chosen theme's colours, kept for that theme, and **Reset** puts them back as the theme has them.
- **Accessibility**: **Text size**, **Reduce motion** (menus, dialogs, drawers and messages come and go at once), **Underline links**, a **Stronger focus outline**, and **Show tooltips**.
- **Account**: Your Stoic Dreams sign-in and Remote Connections.

<!-- /tabs -->
