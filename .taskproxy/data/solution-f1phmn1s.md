---
id: "f1phmn1s"
type: "solution"
name: "Close Tools as the start menu opens, and the menu as Tools opens"
tags:
  - "status:in-review"
  - "problem:the-start-menu-can-t-be-opened-on-a-phone-while-tools-is-open"
order: "zzXzV"
created: "2027-01-01T22:10:00Z"
updated: "2027-01-01T22:10:00Z"
---

## Summary

On a phone, or with Tools floating over the page, the start menu and Tools take each other's place. A tap leaves nothing hovered, so no tooltip stays after it.

## Testing

1. Update Task Proxy on the computer, publish the website, and connect from a phone.
2. Tap Tools, then the Task Proxy logo: the menu opens and stays, with no tooltip left over the bar.
3. Tap a page in it: the page shows.
4. Open the menu again and tap Tools: Tools opens, and closing it shows the page.
