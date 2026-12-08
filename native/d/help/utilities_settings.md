<webui-tabs theme="info" transition-timing="200">
    <webui-button slot="tabs">App Updates</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Checking for Updates**: Click **Check for Updates** to query the server for the latest version.
        - **Installing**: If an update is available, the **Install Updates** button will become active. Clicking it will download the update and automatically restart Task Proxy to apply the new version.
        - **Version Info**: Your current application version is always displayed next to the update controls.
        - **Automatic checks**: Turn on **Check for app and plugin updates every 6 hours**, and the Updates icon at the top, left of Save, checks on its own. When it finds updates, the icon changes and shows how many.
        - **The Updates icon**: Click it any time to check Task Proxy and your installed plugins. It says when there are none; otherwise it lists them, and **Apply Updates** updates the plugins first, then Task Proxy, which restarts.
        </webui-page-segment>
    </webui-content>
    
    <webui-button slot="tabs">Keymap</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Keymap**: Settings' **Keymap** tab lists every keyboard shortcut: what it does, where it works (everywhere, Files, the code editor, another computer's screen), and its keys. Find one by its name or keys.
        - **Changing one**: Click its keys and press the new ones; a second key makes a chord (as {key:editor.foldAll}): press it, or click **Done** for one key. **Escape** cancels. **Add** gives an action another binding, the cross removes one, and **Reset** puts it back as it was.
        - **Already used**: Keys another action has in the same place are said before they're saved: **Swap** gives that action this one's old keys, or **Cancel**. Keys your system keeps, and keys programs in Terminals need (as Ctrl+C), are warned about.
        - **Ready-made sets**: Choose **VS Code** or **JetBrains** and **Use This Set** for their keys for what they share with Task Proxy, then change any. **Reset All** goes back to Task Proxy's own.
        - **Kept for you**: Your keys are kept with Task Proxy, never with a project. **Export** saves them as a file and **Import** reads one, to take them to another computer. Ctrl is Cmd on macOS, so a file from either reads on both. Help, menus and tooltips say your keys as they are now.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Tray Icon</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Tray Icon**: Turn on **Show Task Proxy in the system tray** in Settings' **Tray Icon** card. Its menu runs the open project's favorite scripts by name, **Show** brings Task Proxy's window back, and **Quit** closes it.
        - **Where it shows**: Windows and Linux desktops with a system tray. On GNOME it needs the AppIndicator extension; the card says why it can't show when it can't. macOS isn't supported yet.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Screen Saver</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **What it is**: Settings' **Screen Saver** card blanks every monitor while you're away. It's made for OLED and HDR screens: dim, nearly all true black, with no bright flashes, and nothing kept in one place, so nothing burns in. It doesn't lock this computer.
        - **Choosing one**: **Rainbow Shimmer** is black, with a soft rainbow band gliding across now and then. **Drifting Stars** has a few dim stars drifting, fading in and out. **Drifting Clock** shows the time in dim grey, drifting slowly across the screen. **Pure Black** shows only black, with an OLED screen's pixels all off. The preview shows each, quickened.
        - **Starting by itself**: Turn on **Start when this computer is idle**, and choose how long in **Idle for**. Idle means no key, click or mouse move anywhere on this computer. Where the desktop doesn't say how long it has been idle, Task Proxy goes by its own window and says so in the card.
        - **Working on it from elsewhere**: Turn on **Start while another computer or browser has screens open here**, and once nobody has used this computer for 30 seconds while one has, its screens go dark. What's done on its screens from elsewhere keeps working while the saver shows, and doesn't bring this computer's screens back.
        - **Start Now**: Starts it at once. From another computer or a browser, it starts on this computer's screens.
        - **Coming back**: Any key, click, wheel turn or move of the mouse closes it.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Remote Connections</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Browsers**: Settings' **Remote Connections** tab turns on using this computer's Task Proxy from a browser at www.taskproxy.com, signed in to the same Stoic Dreams account. A new browser waits under **Waiting for Approval** until you approve it here, once its code matches the one on its screen, and each approved browser has its own level: **View**, **Work** or **Commit**.
        - **Your Computers**: Your other computers running Task Proxy, with Remote Connections on, are listed under **Your Computers**. **Connect** asks one to let this computer in: someone at that computer approves it, as a browser, once the code it shows matches the one shown here, and chooses its level. Until then this computer keeps asking, for up to 10 minutes; **Cancel** stops it. Once connected, the card says what that computer lets this one do, and **Open Screen** shows that computer's own Task Proxy here, its Files, Git Controller, Terminals and the rest, working on that computer at that level. While its screen has focus, every key goes to that computer, Tab and Shift+Tab included; press **Shift+Escape** to give the keys back here, then Tab moves on from it as anywhere else.
        - **One way or both ways**: Approving a computer lets it use this one, and gives this one nothing on it. For both to use each other, each approves the other. A computer connected to this one is listed with the approved browsers, with a computer's icon, and can be disconnected or removed as a browser can.
        - **Its key**: Task Proxy remembers each computer's key the first time it connects. If it changes, as after Task Proxy is installed again there, it says so and connects only once you choose **Trust New Key**. **Forget** forgets it.
        - **Run on**: Once a connected computer has the open project too, found by the project's git remote, page scripts, favorites and saved scripts in Terminals show a **Run on** choice. Chosen, the script runs there from that computer's own copy of the project (a page's script needs the project open there), and its output shows in Terminals here as that computer's name and the terminal's, with Stop sent there.
        - **Its AI**: On the **AI** tab, **A provider on another of your computers** writes with one of that computer's providers, such as its Ollama, sending what's being written to that computer. Its keys never leave it.
        - **No loops**: A command passed on from computer to computer is refused once it comes back to a computer it passed through, or has passed through more than 3, so computers that use each other can never send it round and round.
        - **Sync Variables**: Lists the computers approved to sync variables with this one, with when each last synced. **Approve for Sync** adds one of your computers connected with Remote Connections, either way; approve this computer on that one too. Sync is apart from what a computer may do there: any approved computer may sync, whatever its level, and only computers approved here, never a browser. **Remove from Sync** stops your computers sending it changes, and it keeps what it has until you clear it there. **Sync Now** syncs with every one connected. Which variables sync is chosen in the Variables tool.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Performance</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **What it limits**: Settings' **Performance** tab limits the scripts Task Proxy runs, in the Terminal Manager, from pages, and favorites, along with everything they start. Scripts opened in a separate terminal window are not limited.
        - **Priority**: **Low** runs scripts below your other programs. **Lowest** gives them only CPU time nothing else wants.
        - **CPU threads**: Keeps scripts to some of the computer's threads. Tools that size themselves to the computer, such as cargo, start fewer jobs. macOS can only lower priority.
        - **When it applies**: To scripts started after a change. A script already running keeps the limits it started with.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">AI</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Providers**: Settings' **AI** tab has its own tabs, starting with **Providers**, where each provider you add gets a tab. **Add Provider** asks what you want to use: a subscription you already have, through Claude Code, Codex (ChatGPT), GitHub Copilot, Cursor, or Qwen Code; Ollama or LM Studio for free models on this computer; an API key from OpenAI, Anthropic, Google Gemini, Mistral, xAI, DeepSeek, Groq, Cerebras, Together AI, Fireworks AI, or OpenRouter; your company's Azure OpenAI, AWS Bedrock, or Google Vertex AI; or, for those who know how, another server or command. Each choice shows the steps to set it up, with a button to open each site, and each command it needs shown with a **Run** button that runs it in the Terminal Manager, where you can watch it and answer what it asks. Each asks only for what it needs, such as which Claude models to use or whether Ollama is on this computer. API keys stay on this computer and are never shown again. Changes to providers are kept only once you choose **Save Providers**: until then a warning says they aren't saved, and **Discard Changes** goes back to what is saved. Leaving Settings keeps them until you close Task Proxy.
        - **Models**: A server's models are listed once it is saved, and again with **Refresh Models**. Uncheck any you don't want to choose from. Every provider's models show together wherever a model is chosen. **Test** checks the provider answers.
        - **Use AI For**: Turn on Git commit messages, code reviews, pages, scripts, files (Write with AI in Files), plugins (plugins that ask AI to write), or importing markdown files. Each shows a **Write with AI** button, or **Review** or **Suggest with AI**, where it is used.
        - **Default Models**: Set globally, or for this project, for everything or for each use. Each button starts on the most specific one set, and you can pick another for one request.
        - **Instructions**: A tab for the instructions shared by every request, and one for each use, such as commit messages. Each shows the built-in instructions Task Proxy always sends first (on **Shared**, what every request is told about Task Proxy and the project's `.taskproxy` folder: its pages, navigation, variables, and scripts, and how a page's PowerShell blocks run), then a global box, for every project, and one for this project. What you write adds to the built-in instructions, never replaces them. For each tab, this project's box is used in place of the global box when it has text; when it is empty, the global box is used. An empty box adds nothing; the grey text in an empty box is only an example. Edit them here, or from the book button beside each Write with AI button.
        - **What is sent**: What you are working on, with the instructions: the included files' changes, or the whole project for a project review; the page or script being edited; or the files being imported. Ollama and LM Studio keep it on this computer. The subscription tools, the API providers, and the cloud providers send it to their servers. Codex, GitHub Copilot, Cursor, and Qwen Code can also read files in the project, as Claude Code can with Look at the project on, and send what they read.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Local Models</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Ollama**: Settings' **Local Models** tab runs AI drafts on this computer with Ollama, free, with nothing you send leaving it. Its **Ollama** tab says whether Ollama is installed and running, and its version. Install or update it with the step shown, whose **Run** button runs it in the Terminal Manager, then **Check Again**. **Start Ollama** starts it when it's installed but not running.
        - **Keep a model loaded**: How long a model stays in memory after its last request. Longer answers sooner the next time; shorter frees the memory for other programs. **Loaded now** lists the models in memory, how much they take and how much of it is graphics memory, with **Unload**.
        - **Choose a Model**: Models chosen for commit messages, reviews and page drafts, each saying whether it fits your graphics memory (quick), will run on the CPU (slowly), or is too large for this computer, from its memory and graphics cards. **Pull** downloads one, with its progress and **Cancel**; pulling it again carries on from where it stopped.
        - **Installed Models**: Each model pulled, with its family, parameters, quantization, context length and size, and the disk they use together. **Pull Again** gets a model's newest version when there is one, downloading only what changed. **Delete** asks first. Any model in Ollama's library, or on Hugging Face, can be pulled by its name.
        - **Using them**: Add Ollama as a provider on the **AI** tab (**Open AI Settings**). Models pulled or deleted here are offered, or not, at once wherever you choose a model, and each one's suggested limits come from its own context length.
        </webui-page-segment>
    </webui-content>
</webui-tabs>
