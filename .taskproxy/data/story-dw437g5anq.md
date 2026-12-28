---
id: "dw437g5anq"
type: "story"
name: "A website and its dev tools stop taking the mouse once the dev tools open"
tags:
  - "problem:a-website-and-its-dev-tools-stop-taking-the-mouse-once-the-dev-tools-open"
order: "rX0Vj"
created: "2026-12-28T16:49:13Z"
updated: "2026-12-28T16:49:13Z"
problem: "k3v8qz5m1d"
solutions: ["w7c2hn9x4r"]
tasks: ["b6t0jy3p8f"]
---

## Problem

### Summary

With a website's dev tools open, part of the website and most of the dev tools ignore clicks, show the text cursor, and have no context menu. The rest of the website works. The further down the page the website is, the more of the dev tools is lost.

### Who

Anyone inspecting a website on a page on Linux.

### How

1. Open a page with two websites on it, and scroll to the second.
2. Right click the second website and choose **Inspect Element**: the dev tools open along its bottom.
3. Move the mouse down the website and click in the dev tools, or dock them on the right and click there.

## Implemented

### Give a website's dev tools the mouse where they show

#### Summary

With the dev tools open, at the bottom or on the right, all of the website and all of the dev tools take the mouse, wherever the website is on the page.

#### Testing

1. On Linux, open a page with two websites, scroll to the second, right click it and choose **Inspect Element**.
2. Move the mouse over the whole website: all of it responds, down to the dev tools.
3. Click the dev tools' tabs, then dock them on the right and do the same there.
4. Scroll back to the first website: it responds, and so do the address fields and edges around both.

#### Tasks

- **Place websites in a layer that takes the mouse only where they show** (Done): Replace the pass-through layer websites are placed in, inside which GTK looks for a website's dev tools at the wrong place.
