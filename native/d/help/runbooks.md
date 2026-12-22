---
title: "Runbooks Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Runbooks -->

- **What a runbook is**: A page that walks through an incident step by step, each segment a step with what to check and the script, request or query that checks or fixes it. Mark a page as one with `runbook: "true"` in its front matter.
- **The list**: **Runbooks**, among the project's screens, lists them with when each last ran; click one's title, or **Open** at its row's right, to open it. With none yet, it says what a runbook is. One never run, or not run for 90 days, is marked **Check it**, to check it still works.
- **Running one**: Open it and click **Start Runbook** in its bar. Each step then has **Step … done** and its notes; a step is marked done by itself when its script finishes, and shows how each of its scripts ended. The bar counts the steps done. One runbook runs at a time: while another is going on, its bar says to finish that one first.
- **Pictures in notes**: Drag a screenshot or any file from your file manager onto a step's notes: it's copied into the project's `.taskproxy/files/runbooks` folder, and its markdown goes where you let go, so the run's record shows it.
- **Drafted with AI**: With pages turned on in Settings' AI tab **Use AI For**, **Draft a Runbook with AI**, at the header's right, opens a dialog for **What happened** in an incident: your notes, what was checked and what fixed it, or a run's record (under **Start from a run's record**, the project's runs' records are listed newest first, and **Use …** puts one in). **Draft Runbook**, at the dialog's right, drafts a runbook page from it, added at the end of the navigation and opened, its steps to read through and check.
- **Telling people**: A `taskproxy-tell` block in a step (`who`, `how`: `channel`, `email` or `copy`, `to` for an email, and `message`) drafts its message from the page's values, to edit in place, then **Send to the Channel** (Team Notifications' channel), **Write the Email** or **Copy the Message**. **Draft Again** puts back the drafted message. While a runbook runs, the step notes who was told and when.
- **From the logs**: A watched pattern on the Logs page can name its runbook; its alert then offers **Open Runbook**.
- **The record**: **Finish Runbook** keeps the run in `.taskproxy/runbooks/`, committed with the project: when it started and ended, each step done or not and when, its scripts and how they ended, and your notes, to start the write-up from.
- **With the AI Guide**: the **Guide** in Tools' **AI** tab (or **{key:ai.guide}**) offers **Draft a Runbook with AI** here too, opening the same dialog as the button at the top right.

<!-- /tabs -->
