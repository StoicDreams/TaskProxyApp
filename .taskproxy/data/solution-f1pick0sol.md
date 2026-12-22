---
id: "f1pick0sol"
type: "solution"
name: "Choose files and folders in a dialog that looks like the Files page"
tags:
  - "status:in-review"
  - "problem:adding-a-file-to-an-ai-chat-pushes-the-message-field-and-send-out-of-the-panel"
order: "rX0WJ"
created: "2026-12-21T23:00:00Z"
updated: "2026-12-21T23:00:00Z"
---

## Summary

Every place that asks for a project's file, folder or script now has a button that opens a dialog. The dialog shows the project's files as the Files page does: the same icons, indentation, git marks, dimmed ignored files and keys, with a field finding files by name and **Hide ignored**. In a chat several files can be chosen at once, and the message field and **Send** stay in reach however many files are attached or however short the panel is.

## Testing

1. Open a chat in Tools' **AI** tab and choose **Add Files**: a dialog opens, and the chat behind it doesn't move.
2. Open some folders, click a few files, click one again to take it back, then choose **Add**: they show by the message field, and **Send** is still there.
3. Add many files: their chips scroll in a few rows. Make the panel very short: the chat scrolls to **Send**.
4. Add a trigger. **Choose a Script** shows only the project's scripts, in their folders. **Choose a File or Folder** under **When files change** takes a folder.
5. On the Logs page, add a log source: **Choose a Log File** shows ignored files, dimmed.
6. On Parts, Agents, Services, Setup, Servers, Git Across Repos' **Scripts** tab and the Git Controller's Ignore tab, choose a file or folder the same way, and a page's file input too.
