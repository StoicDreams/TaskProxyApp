---
id: "hg9cp0dp44"
type: "story"
name: "Part of a website on a page stops taking the mouse"
tags:
  - "problem:part-of-a-website-on-a-page-stops-taking-the-mouse"
order: "rX0Vj"
created: "2026-12-28T16:49:50Z"
updated: "2026-12-28T16:49:50Z"
problem: "jjhft477yc"
solutions: ["nd3t8xt6t7"]
tasks: ["g6mv43zzme"]
---

## Problem

### Summary

Part of a website shown on a page, and its dev tools when they're docked on the right, ignores clicks and has no context menu, as if something invisible were over it. The rest of the website works.

### Who

Anyone using websites on a page on Linux, with Tools open and not docked.

### How

1. Open a page with a website on it.
2. Open Tools, not docked: the website shows over it.
3. Inspect an element of the website, and dock the dev tools on the right.
4. Click in the dev tools.

## Implemented

### Show the Tools drawer over websites

#### Summary

Tools, opened without being docked, shows over a page's website and its dev tools instead of behind them, so what takes the mouse is what shows there. Closed, the whole website takes the mouse again.

#### Testing

1. On Linux, open a page with a website, then open Tools without docking it: all of it shows, over the website.
2. Close Tools, right click the website, choose **Inspect Element**, and dock the dev tools on the right: their tabs and the website take clicks, and both have their context menus.
3. Open Tools again: it covers the dev tools' right side, and closing it gives that side back.

#### Tasks

- **Paint an undocked drawer in the window, over websites** (Done): Let a Fabric UI area paint in its window rather than on a surface under it, and have the drawers do so while they aren't docked.
