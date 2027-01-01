---
id: "t4bpr0j0p"
type: "problem"
name: "A plugin tab shows the previous project after switching projects"
tags:
  - "bug"
order: "zzXh"
created: "2026-12-31T16:00:00Z"
updated: "2026-12-31T16:00:00Z"
---

## Summary

After another project opens, its tab of a plugin's page that was showing in the project before, such as GitHub's **Actions**, shows that project's content. **Refresh** then fails, saying the repository is not one of this project's GitHub repositories.

## Who

Anyone with the same plugin page open as a tab in several projects.

## How

Open **Actions** as a tab in two projects, each on its own GitHub repository. In the second, show another tab. Show **Actions** in the first, open the second project, and choose its **Actions** tab.
