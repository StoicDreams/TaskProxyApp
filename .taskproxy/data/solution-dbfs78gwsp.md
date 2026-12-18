---
id: "dbfs78gwsp"
type: "solution"
name: "Say why two computers didn't connect, on both of them"
tags:
  - "status:in-review"
  - "problem:my-computers-on-the-same-network-don-t-connect-so-variables-never-sync"
order: "rX0Vu"
created: "2026-12-18T16:00:00Z"
updated: "2026-12-18T20:00:00Z"
---

## Summary

A connection that doesn't open now says how far it got, on both computers: nothing from the other computer arrived (a firewall on one of them is most likely blocking Task Proxy, with where to allow it on a Mac, Windows and Linux), the two heard each other but found no way through, the connection couldn't be secured, or the other didn't answer. The computer being connected to says it in its alerts too. Syncing also needed each computer allowed on the other, which Allow now does in one step.

## Testing

1. Install the next version on both computers, turn on **Allow** for each on the other, and choose **Connect**.
2. If it still doesn't connect, read what's said under Your Computers on both computers, and allow Task Proxy in the firewall it names.
3. Once connected, choose **Sync** and check a synced variable arrives on the other computer.
