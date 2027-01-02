---
title: "Project Management"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Adding Projects -->

- **Single Project**: On Settings' **Projects** tab, click **Add Project** at the top right. In its dialog, type a **Project Name** if you like, then click **Choose Folder** and choose a local directory. (Before there's a project, the first page offers the name and **Select Project Folder** itself.) Task Proxy keeps the project's pages, navigation and variable definitions in a `.taskproxy` folder there, made when first needed.
- **Multiple Projects**: Click **Add Multiple Projects**, beside **Add Project**, to add several directories at once. It says which were added, and why any weren't.
- **Existing Projects**: Selecting a folder that already contains a `.taskproxy` directory automatically loads its existing configuration.
- **Start With One Job**: Settings shows it across the top of the page for a project until you choose a job to try first in it: **Read Its Logs**, **Link Its Tickets**, **Keep Its Docs**, **Run Its Services**, or **Check Its Setup** (what this computer is missing for it). Each goes there; **Not Now** puts it away.

<!-- tab: Your Projects -->

- **The list**: Settings' **Projects** tab shows every project you added as a tile, with its folder and its repositories' git and CI status, or **Up to date**. The open project's tile is outlined. **Find a project** narrows them by name or folder.
- **Switching Projects**: Use the **Project** dropdown at the top of the left navigation, under the logo, to open another project. Task Proxy reopens it on the page you left it on.
- **Renaming**: Click the pencil beside a project's name, on its tile or beside **Current project:** at the top of Settings, type the new name and click **Rename**. This changes its name in Task Proxy only.
- **Its icon**: Click a project's icon (its initials until one is chosen) to choose one of its images, or **No icon**. It shows beside its name, here and in the navigation, and is saved in `.taskproxy/Project.json`, so everyone working on the project sees it.
- **Git Across Repos**: **Git Across Repos** pulls, pushes, branches, commits and runs scripts in many of your projects at once.

<!-- tab: Import -->

- **Pages from markdown**: Settings' **Import** tab turns a folder of the project's markdown files into pages, nested in the navigation as they are in its subfolders. The files themselves are left as they are.
- **Choosing**: Choose the **Folder** (or the whole project), then whether the pages go **In a new folder** (named in **Folder name**) or **At the top of the navigation**, and click **Import Pages**. Files that can't be read as text are left out, and said.
- **Suggest with AI**: With importing markdown files turned on in Settings' **AI** tab (**Use AI For**), **Suggest with AI** asks for each page's title, description and navigation folders. They're shown in a table to change before importing (separate navigation folders with /), and used by **Import Pages**. **Clear Suggestions** drops them.

<!-- tab: Search -->

- **Opening it**: The magnifying glass in the title bar, or **{key:search.open}** anywhere, opens Search over the page (again, or Escape, closes it). Move it by its header and size it by its corner: it opens where you left it. Files' **Search Every File** opens it with All Files on and the editor's selection to search for.
- **Where it searches**: Choose any of **This Page** (while a page shows: its text, scripts and front matter), **All Pages**, **This File** (while Files shows one), **All Files** (what `.gitignore` leaves out, `.git`, files that aren't text and files over 5 MB left out) and **Pending Changes** (the changed lines of the Git Controller's chosen repository). This Page, All Pages and All Files are on to start with. The choices are kept for each project, and **{key:search.open}** turns All Pages and All Files back on as it opens Search; one that doesn't apply where you are comes back when it does.
- **How**: **Match Case**, **Whole Word** and **Pattern** (a regular expression). For files and changes, patterns of files to search (`src/**, *.rs`) and to leave out.
- **Results**: Searched as you type, once typing pauses. Grouped by where they were found, with a count for each. Up and Down move through them, and Enter or a click opens one with what was found highlighted: on a page, its segment scrolled to and outlined for a moment, the words found marked; in Files, the match chosen and every other place it is in the file marked; in the Git Controller, the change's diff scrolled to its line, the words marked on it. The marks stay until you edit, open another result, or press Escape (with Search closed). Search stays open for the next one.
- **Secrets**: Every secret value is masked before anything is searched, so a secret is never found or shown, here or from a remote browser.

<!-- tab: Danger -->

- **Removing**: On Settings' **Danger** tab, click **Remove Project** and confirm with **Remove Project** in the dialog to take the open project out of Task Proxy. This action is safe and will **not** delete your actual files or the `.taskproxy` folder; add it again from the **Projects** tab.
- **Update All Pages**: Writes every page in every project in Task Proxy's page format: a title and subtitle as front matter, and segments separated by `<!-- segment -->` lines, so pages read well in any markdown viewer. Pages in the older format are read as they are, and each is written in the new one when it's next saved; this writes them all now, after asking (**Update Pages**). Pages already in the new format aren't changed. The changed pages show in each project's Git Controller, to commit.

<!-- /tabs -->
