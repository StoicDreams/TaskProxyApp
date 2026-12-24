---
id: "m1phones"
type: "solution"
name: "Show one thing at a time in a phone's width"
tags:
  - "status:in-review"
  - "problem:task-proxy-can-t-be-used-from-a-phone"
order: "zzX3"
created: "2026-12-23T23:55:00Z"
updated: "2026-12-23T23:55:00Z"
---

## Summary

In a window narrower than 600 points, Task Proxy shows the page or Tools, each at the whole width. The bar keeps Search, Save and Tools, and the start menu has the project, the environment and the other buttons. Files, and the Git Controller's Commit tab, show their list or the chosen file. Settings' tabs are above what they show. How Tools is docked on the computer isn't changed from a phone.

## Testing

1. Update the app on the computer, and connect to it from a phone.
2. Open Tools and close it with its ✕: the page is back at the whole width.
3. Open the start menu from the logo: change the project, then open Help.
4. In Files, open a file, then go back to the files with the strip at the left.
5. In the Git Controller, choose a changed file: its changes show, and the strip at the left goes back to the commit.
6. On the computer, the window looks as it did, with Tools docked as it was.
