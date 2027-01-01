---
id: "t4bpr0j0s"
type: "solution"
name: "Read each tab again for the project that opens"
tags:
  - "status:in-review"
  - "problem:a-plugin-tab-shows-the-previous-project-after-switching-projects"
order: "zzXi"
created: "2026-12-31T16:00:00Z"
updated: "2026-12-31T16:00:00Z"
---

## Summary

The page shown when another project opens is let go of, so a tab of the same address in the next project is read for that project.

## Testing

1. Open **Actions** as a tab in two projects with different GitHub repositories, and leave the second on another tab.
2. Show **Actions** in the first, open the second project, and choose its **Actions** tab: it lists the second project's runs.
3. Choose **Refresh**: the runs are read again with no error.
