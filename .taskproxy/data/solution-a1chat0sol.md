---
id: "a1chat0sol"
type: "solution"
name: "Chats in Tools' AI tab, with the exact model version that ran"
tags:
  - "status:in-review"
  - "problem:there-s-no-way-to-chat-with-an-ai-about-a-project-in-task-proxy-or-see-which-model-version-answered"
order: "rX0WG"
created: "2026-12-21T20:00:00Z"
updated: "2026-12-22T01:00:00Z"
---

## Summary

Tools' **AI Guide** tab is now **AI**. Its **Guide** stays as the first tab, and beside it each chat is a tab of its own.

- **New Chat** asks for a name, a model and a project (the open one at first). The open chats and the one shown come back after a restart. Closed chats are listed under **Chats in** the open project, to open again. **Tabs for** shows **This Project**'s chats only or **All Projects**', and is kept.
- Messages are sent with **Send** only (Enter starts a new line), and replies stream in as markdown. Under each reply is the exact model that wrote it, as its provider said.
- Pictures and text files can be dropped on a chat, or picked from its project with **Add Files**. A message that can't be sent stays in the field, saying why.
- In a trusted project a chat can read and search the project's files. It asks (**Deny** / **Allow**) before it writes or edits a file or runs a command; commands run in Terminals. This works with every kind of provider: Claude Code with its own tools, API providers through tool calling, and other commands step by step.
- **Stop** is there while a chat answers. The **Model** list switches a chat to another model, which is sent the whole chat.
- The right side, **Running**, lists every chat answering in any project, each with its **Stop**. **One at a Time** shows one side only, as Terminals does.
- Chats are a **Use AI For** entry, **AI Chats**, with their own default model and instructions. They are kept encrypted on this computer.
- In Settings, each model shows the exact model it last ran as and the day it was seen, or **Not run yet**. Claude Code's card has **Check Versions**, which asks Claude Code without using any of the plan.

Each chat's **Permissions** is **Ask First** or **Auto**. In Auto it works without asking about each step, through Claude Code's own auto mode, or, with Task Proxy's tools, a separate check of each command by the chat's model. Whatever isn't clearly safe and part of what was asked still asks, saying why.

What keeps a chat to what was allowed:

- A model can use only the tools it was offered, in a project that's still trusted when the tool runs.
- **Stop** ends the command that's running, and nothing after it runs.
- Claude Code counts as out of Auto only once it confirms it. If it doesn't, it's ended.
- A reply cut short, or a tool asked for with input that can't be read, runs nothing.
- Two messages sent at once start one reply, and each Claude Code provider has a session of its own.
- A file is judged, named and written by where it really is, links followed; one outside the project, or in git's own files, is refused.
- A tool asked for without everything it needs does nothing, rather than empty a file.
- Secrets are masked in what tools were called with too, each time it's sent again.
- Claude Code that doesn't start, or goes silent past its model's time limit, is ended, saying so.
- **Permissions** and **Model** show what's kept, not what was chosen, until the change is kept. A chat that can't be deleted keeps its tab and says why.

## Testing

1. In Settings' AI tab, turn on **AI Chats** under Use AI For.
2. On Claude Code's card, choose **Check Versions**: each model shows "Runs as claude-…, seen" with today's date.
3. Open Tools' **AI** tab (Ctrl+Shift+I). The **Guide** tab is first, with no close button, and works as before.
4. Choose **New Chat**: the open project is chosen. Start a chat with Claude Code, and one with an API provider.
5. In each, ask it to change a file. Check that it asks first, that **Deny** leaves the file alone and **Allow** changes it, and that the exact model shows under its reply.
6. Drop a screenshot on a chat and ask about it. Pick a file with **Add Files** too.
7. Ask something long, switch to another tab and another project, and check it shows in **Running**. Stop it there: the reply says "Stopped."
8. Switch a chat to another model with **Model** and ask a follow-up: the new model knows the chat so far.
9. Close a chat's tab and open it again from **Chats in**. Restart Task Proxy: the open chats are back.
10. With chats of two projects open, choose **Tabs for: This Project**: only the open project's tabs show, and after a restart still. Open the other project's chat from Running: All Projects is chosen and its tab shows.
11. While a chat asks before a change, choose **Stop**, then send another message: it answers, with no error about the stopped step.
12. On the Claude Code card in Tools' Settings, AI, set **Tools in chats** to **Task Proxy's** and save. In a chat with Claude Code, ask it to change a file: it asks first with Task Proxy's step, and its reply shows once it's whole. Set it back to **Its Own**: replies show as they're written again.
13. Start a chat with **Permissions** on **Auto**, with Claude Code and with an API provider, and ask each to change a file and run the project's tests: they carry on without asking, and an API provider's show as "Allowed by Auto". Ask the API provider's chat to change `.env`: it asks, saying why.
14. While a chat in Auto answers, switch it to **Ask First**: its next change or command asks.
15. In a chat's message field and the Guide's question field, press Enter: it starts a new line. Only **Send** and **Ask** send.
16. Ask a chat to run something long, such as a development server, and allow it. Choose **Stop**: it ends in Terminals too, and the chat says "Stopped."
17. With two Claude Code providers set up, switch a chat from one to the other: it still knows the chat so far.
18. In a narrow Tools panel, open the **AI** tab: the chats show first, and clicking a chat in **Running** brings it into view.
19. With **Tabs for: This Project**, start a chat for another project: its tab shows.
20. On Claude Code's card, under **Limits per model**, set a short time for a model, and ask it something: once it says nothing for that long, the chat says it was ended. Leave its question unanswered for longer than that: it still waits.
