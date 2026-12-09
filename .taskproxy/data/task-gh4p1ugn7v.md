---
id: "gh4p1ugn7v"
type: "task"
name: "A plugin's pages show once its settings are saved, and alert links keep the layout"
tags:
  - "status:in-review"
  - "solution:tasks-the-built-in-task-system"
order: "170VZ"
created: "2026-12-09T05:00:00Z"
updated: "2026-12-09T05:00:00Z"
---

## Summary

(2026-12-08, Claude.) Saving a plugin's settings (a GitHub token) left the nav without its pages until something else listed the plugins again: saving, using in a project and choosing a sign-in now tell every screen (`plugins-changed`), and the Plugins screen and a plugin page's setup count a save as a change. Following a link in Alerts no longer closes a docked Tools drawer, and opens its page in a new tab of the focused pane when split.

## Notes

**Check by hand:**
1. Plugins → GitHub, save a token: GitHub's folder shows in the nav at once.
2. With pages split and Tools docked on Alerts, click a notification's link: the page opens in a tab, the split and Tools stay.
