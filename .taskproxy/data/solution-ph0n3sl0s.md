---
id: "ph0n3sl0s"
type: "solution"
name: "Send less to a remote browser, take taps at once, and let it switch projects"
tags:
  - "status:in-review"
  - "problem:task-proxy-in-a-phone-s-browser-doesn-t-answer-taps-or-switch-projects"
order: "zzXq"
created: "2027-01-01T20:00:00Z"
updated: "2027-01-01T20:00:00Z"
---

## Summary

Screens are compressed, and pictures follow a few at a time once they're drawn. Taps and keys are sent without waiting for the answer before them. A browser at **Work** or above can open any of the computer's projects, or close the open one, and the computer's window follows.

## Testing

1. Publish the website and Task Proxy, and restart Task Proxy on the computer.
2. Connect from a phone and open the start menu: it shows within a second or so, with icons filling in after.
3. Tap a page, then open Tools and close it: each tap acts at once.
4. Choose another project: it opens on the phone, and the computer's own window shows it too.
5. Open another project on the computer: the phone follows.
