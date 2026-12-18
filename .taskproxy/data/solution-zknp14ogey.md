---
id: "zknp14ogey"
type: "solution"
name: "Allow, Connect and Sync per computer, in one table, with no approvals"
tags:
  - "status:in-review"
  - "problem:connecting-my-computers-takes-approvals-and-a-confusing-list"
order: "rX0Vu"
created: "2026-12-18T16:00:00Z"
updated: "2026-12-18T20:00:00Z"
---

## Summary

Your Computers is a table: Computer, Status, Allow, Sync, Connect. **Allow** lets that computer connect to this one with everything and sync variables with it. **Connect** connects once the other computer allows this one, and keeps trying until it does. **Sync** connects if needed and syncs now. Once connected, **Disconnect** and the screen button are in the computer's own row. A status is said once, with more in its tooltip, and why a computer didn't connect is said under the table. Browsers signed in to the account connect without approval, with everything; **Remove** keeps one out for 10 minutes. The separate approval and Sync Variables lists are gone.

## Testing

1. Open Tools, Account, Remote Connections, and check Your Computers is a table with each computer's buttons in its own row.
2. Turn on **Allow** for another computer, and on that computer turn on **Allow** for this one.
3. Choose **Connect**, then the screen button, and **Disconnect**.
4. Choose **Sync**, and check the variables switched to Sync match.
5. Connect from a browser signed in on www.taskproxy.com, and check it connects without approval.
