---
id: "r8a46m6px5"
type: "solution"
name: "Connect to your computers from the Account panel, inside the site"
tags:
  - "status:in-review"
  - "problem:connecting-from-www-taskproxy-com-remote-doesn-t-work"
order: "rX0Vv"
created: "2026-12-18T21:00:00Z"
updated: "2026-12-18T21:00:00Z"
---

## Summary

The separate /remote page and its sign-in are gone. Signed in, the website's Account panel lists your computers with Remote Connections on, each with Connect. Connect opens /remote as a page of the site, which shows Connecting when it takes a moment, then the computer's Task Proxy filling the page; a failed connection goes back to the list with an alert saying why, and /remote with no connection says Not Connected. Browsers connect without approval; a computer on an older version is said to need updating.

## Testing

1. Publish the website and a Task Proxy release with Remote Connections on.
2. Sign in on www.taskproxy.com, open the Account panel, and choose Connect for a computer.
3. Check Connecting shows, then its Task Proxy, and that Disconnect ends it.
4. Turn the computer's Remote Connections off, choose Connect again, and check the list says why it failed.
5. Open www.taskproxy.com/remote directly, and check it says Not Connected.
