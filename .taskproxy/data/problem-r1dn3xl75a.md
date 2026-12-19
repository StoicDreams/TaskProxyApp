---
id: "r1dn3xl75a"
type: "problem"
name: "Publish fails now and then on the Remove Browser test"
tags: []
order: "rX0W1"
created: "2026-12-19T03:00:00Z"
updated: "2026-12-19T03:00:00Z"
---

## Summary

CI and Publish fail now and then on `remote::tests::removing_an_approved_browser_asks_in_a_dialog`: the Remove Browser dialog isn't there after Remove is clicked. Run again, it passes.

## Who

Me, publishing Task Proxy, and anyone whose CI runs the native tests on a busy machine.

## How

1. Run the native tests on a loaded machine (about 7 runs in 200 of that test fail under load).
2. See "no AlertDialog \"Remove Browser\"".
