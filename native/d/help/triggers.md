---
title: "Triggers Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Triggers -->

- **Opening it**: Click **Triggers** among the project's screens at the bottom of the navigation.
- **What they are**: Scripts that run on their own: on a schedule, when files change, after a pull, checkout or commit, or when the project opens.
- **On this computer**: Each trigger's **On here** switch turns it on here only, so a teammate's triggers never run on your computer unasked. **Pause every trigger** stops them all until it's switched off again.
- **Running**: A trigger runs in Terminals as "Trigger: its name", saying what started it, and its runs queue rather than overlap. A failed run says so in an alert. **Run Now** runs one at once, asking first in a protected environment. Each shows when it runs, its last run and what started it.
- **Trusted projects**: Triggers run only once the project is trusted, as its scripts do.

<!-- tab: Listing Triggers -->

- **Add Trigger** (at the top right), or **Edit** on one, opens a dialog of choices; **Save Trigger** is at the right, **Cancel** and **Delete Trigger** (asked first) at the left. With none yet, the page says what triggers are, with **Add Trigger**. It says what's missing until it can be saved.
- **What it runs**: **A script of the project**, found among its `.ps1` files (it's named after it until you name it); **An agent**, chosen from the project's agents; or **A command**, typed.
- **When it runs**: **Each day at** a time, or **Or repeating** every so often, chosen from lists, with **Weekdays only**; **When the project opens**; **After a** pull, checkout or commit, and **Only when these files changed**; **When files change**; **For new log entries matching** one of the project's saved searches (from Logs' reports), or a search typed; **When a pipeline is** failing, passing or finishing; and **New tickets**: every one, or those matching a search. Files are chosen from the project's folders: a folder chosen stands for everything in it (`src/styles/**`), a file for itself, and the pattern can be narrowed by typing (`src/**/*.scss`).
- **Where**: `.taskproxy/triggers.json`, committed with the project. **Open triggers.json**, at the top right, opens it in Files once it exists.
- **A trigger**: its `id`, `name` and `run`: a `.ps1` of the project or a command, run in PowerShell in the project's folder. Or `agent`, an agent's id (Agents), whose job starts in its place.
- **When**: `schedule` with `at` (`"08:30"`, each day), `weekdays` (Monday to Friday only) or `every` (minutes); `files`, a pattern of the project's files (`src/**/*.scss`; a name alone matches it in any folder); `git`, any of `pull`, `checkout` and `commit`, with `changed` to run only when files matching a pattern changed in it (as `package-lock.json`); `logs`, a search of the logs indexed on the Logs page (`level:error`, `"payment failed"`), for each look that finds new entries matching it (what was there when it first looked doesn't count); `pipeline`, `failed`, `passed` or `any`, for one of the project's repos' CI finishing that way for its pushed commit (as the branch picker shows it); `open` for the project opening; `tickets`, a search of the project's ticket plugins' open tickets (`*` for any), with `ticketsEveryone` for everyone's and not only yours, for each new ticket it finds (asked every 5 minutes; what was there when it first looked doesn't count). With `agent` in place of `run`, an error in the logs or a new ticket can start an agent's job to look into it, told what started it.
- **With the AI Guide**: Tools' **AI Guide** tab (or **{key:ai.guide}**) offers **Suggest triggers** here: AI reads the project's scripts, `package.json` scripts, CI workflows and services (secret values masked), and proposes triggers such as installing packages after a pull or building styles when they change. They show in a dialog, new and changed ones checked with why; only those you leave checked are saved, with **Apply**, and none runs on this computer until you turn it on.

<!-- /tabs -->
