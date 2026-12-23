---
id: "k3yc0deshs"
type: "solution"
name: "Allow shows the computer's key code first"
tags:
  - "status:in-review"
  - "problem:a-computer-is-allowed-without-seeing-which-one-it-is"
order: "rX0WS"
created: "2026-12-22T22:00:00Z"
updated: "2026-12-22T22:00:00Z"
---

## Summary

Allow and Trust New Key show that computer's key code to compare before going ahead. Each computer shows its own code above its table. Browsers still connect without being asked.

## Testing

1. On two computers, open **Your Computers**: each says its own key code.
2. Turn on **Allow** for the other: the dialog shows the same code as the other computer does.
3. Choose **Cancel**: it isn't allowed. Turn it on again and choose **Allow**: it is.
4. Connect from a browser signed in to your account: nothing is asked.
