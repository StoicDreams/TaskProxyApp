---
title: "Variable Management Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Variable Scopes -->

Variables in Task Proxy are prioritized by scope to allow local overrides of broader settings. When a variable is requested, Task Proxy checks in this order:
1. **Page Scope**: Variables used by the page shown, with the values set for it. Highest priority.
2. **Project Scope**: Variables defined for this project. Their names and defaults are saved in `.taskproxy`, and the values you enter stay encrypted on your computer.
3. **Global Scope**: Variables saved in the app's secure local storage, persisting across all projects. Useful for personal secrets (like API keys or PATs).

The Variable Manager has a tab for each scope: **Page**, **Project** and **Global**. The one you were on is kept for each project.

<!-- tab: Environments -->

- **Switching**: The active environment shows in the title bar, in its colour, while a project is open: choose another there, or with the **Environment:** dropdown on the Project tab, to swap between variable sets (e.g., `dev`, `prod`). Both show it in the same colour. Environments belong to each computer's own copy of a project. While another computer's screen is open, the title bar's says **This computer:**, since that computer's own is in the title bar on its screen.
- **Managing**: Click **Manage Environments** beside it. Its dialog renames environments (**Save …** each new name), deletes one (**Delete …**, asked first), and adds new ones (**New Environment Name**, then **Add Environment**). **Done** closes it.
- **Colours**: Under **Manage Environments**, choose each environment's colour for the header. Until you do, one named for production (`prod`, `production`, `live`) is red, staging and testing amber, and the rest blue.
- **Protected**: Tick **Protected** for an environment where mistakes matter. While it's active, a page's script or request, a favorite, and the project's own script files (from Terminals, Files or Parts) ask first, naming it, before they run; a browser or another computer is refused until it's confirmed there. A script run on another of your computers (**Run on**) in a protected environment there asks here, naming it and that computer. The Git Controller's **Run Before Commit**, Git Across Repos' scripts and commits, starting the project's **Services**, a **Servers** command, and an agent's script (even one it may run alone) ask too, naming each project's protected environment. A page script, request or Git Across Repos command that looks like it deletes data (removing files, dropping or emptying tables, a `DELETE` request, `git reset --hard` or a force push, deleting cloud resources) asks for the environment's name to be typed before **Yes, in …** (naming it). Commands typed into a terminal, and Task Proxy's own setup steps, don't ask.
- **Websites' data**: Under **Manage Environments**, choose whether websites in this project's pages keep their sign-ins and data **Apart for each environment** or **Shared by every environment**.
- **.env files**: Under **Manage Environments**, choose one of the project's `.env` files and an environment (**Into environment**), and **Import** reads its values into it, defining any name the project doesn't have yet (secret when its name says so, as `API_TOKEN`). **Save … as .env** (named for the active environment) writes the active environment as a `.env` file where you choose, never into the project, so its secrets aren't committed.
- **Comparing**: **Compare Environments** lists every project variable in each environment, secrets hidden, and warns when one is missing somewhere or a secret has the same value in two. **Hide Comparison** closes it.
- **Storage**: Each environment's values are encrypted and kept on your computer, so they are not committed. Variable names, types, and default values are saved to `.taskproxy/Variables.json`, which is committed with your project.

<!-- tab: Sync -->

- **Your computers**: Global and project variables can sync with your other computers running Task Proxy, allowed in Tools, **Account**, **Remote Connections**, **Your Computers** (and this computer allowed there). Values go only between your computers while they're connected, directly or through Remote Connections' encrypted relay when they can't reach each other, which can't read them, and browsers never get them.
- **Choosing what syncs**: Each variable's sync button (the arrows in its row) switches it on or off; it's off until you switch it on. **Sync every global variable with your computers** (or **Sync every project variable with your computers**) switches a whole scope on, and a variable switched off then is left out. Hover over the button to see whether it syncs, and when it last changed on another computer.
- **Projects**: A project is matched on your computers by its git remote, not its folder. A project with no remote, or one whose remote differs, can be linked by hand: choose it in **Same project on another computer** and **Link** (**Unlink** undoes it). Each environment's values sync to the same environment there.
- **Changes**: A change reaches your computers that are connected at once. One that was off catches up the next time it's connected to any of your computers that has the change. Clearing or deleting a variable syncs too.
- **Both changed**: When a variable changed on two computers before they synced, both values are kept, and each computer uses its own until you choose one with its **Keep** button. The value you keep reaches the others.

<!-- tab: Using Variables -->

- **In Scripts**: Task Proxy automatically injects your variable values into PowerShell scripts when executing them. Define them as standard PowerShell variables (e.g., `$MyVariable`).
- **In Pages**: Use all-caps snake case wrapped in curly braces (e.g., `{MY_VARIABLE}`) to inject a variable directly into your custom page markdown.
- **Adding Variables**: Click **Add Variable** at the top right (on the Project and Global tabs) and type its key, or choose one of the names offered in the dialog, then **Add Variable**. **Add …** below the tabs adds one of those names at once: the names the open page uses and the other scope has (the Global tab's from the page and project, the Project tab's from the page and global) that this scope doesn't have yet.
- **Values**: Values show masked until you click into one to edit it. Each row's buttons copy a page value to the **Project** or **Global** scope, or a project value to Global, **Clear Value**, **Copy Value to Clipboard**, and last **Delete Variable** (**Clear Value** and **Delete Variable** ask first).
- **As environment variables**: Tick a project variable's **Env** checkbox (its tooltip says what it does) to pass it, as an environment variable of the same name, to every program Task Proxy runs for the project: scripts and Terminals (page blocks, favorites, triggers, **Run Before Commit**, Files, Parts, Services and Servers), the **Tests** page's finding, running and coverage, language servers, **Setup**'s checks, AI commands and agents, and the tools opened beside the project (VS Code, GitKraken). It gets the value for the active environment, as a script's `$variable` would (the project's value, else the global one, else its default); one with no value isn't set. Only the names ticked are saved, in `.taskproxy/Project.json`, committed with the project; the values stay encrypted on your computer. Programs started after a change get it, and a language server running for the project starts again with the new values. An untrusted project's programs get none.

  For example, a `nuget.config` whose private feed signs in with `%GH_USER%` and `%GH_PAT%`:

  ```xml
  <packageSourceCredentials>
    <github>
      <add key="Username" value="%GH_USER%" />
      <add key="ClearTextPassword" value="%GH_PAT%" />
    </github>
  </packageSourceCredentials>
  ```

  Add `GH_USER` and `GH_PAT` as project variables, set their values, and tick **Env** on both: `dotnet restore`, the Tests page and the C# language server then sign in to the feed, with nothing set on your computer.
- **Favorites**: A favorite script's parameter read **From data** takes its value from a variable chosen in its list (the project's and global ones), or from a key typed; left on its own name, it reads the variable named as the parameter.
- **Variable Toggles**: Use the **Enabled** chips (**Page**, **Project**, **Global**) under the title to quickly test scripts or pages without Page, Project, or Global variables interfering.

<!-- /tabs -->
