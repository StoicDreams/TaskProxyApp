---
id: "nd3t8xt6t7"
type: "solution"
name: "Show the Tools drawer over websites"
tags:
  - "status:in-review"
  - "problem:part-of-a-website-on-a-page-stops-taking-the-mouse"
order: "rX0Vj"
created: "2026-12-15T15:45:22Z"
updated: "2026-12-15T15:45:22Z"
---

## Summary

Tools, opened without being docked, shows over a page's website and its dev tools instead of behind them, so what takes the mouse is what shows there. Closed, the whole website takes the mouse again.

## Testing

1. On Linux, open a page with a website, then open Tools without docking it: all of it shows, over the website.
2. Close Tools, right click the website, choose **Inspect Element**, and dock the dev tools on the right: their tabs and the website take clicks, and both have their context menus.
3. Open Tools again: it covers the dev tools' right side, and closing it gives that side back.
