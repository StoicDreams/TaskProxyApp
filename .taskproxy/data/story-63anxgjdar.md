---
id: "63anxgjdar"
type: "story"
name: "Websites"
tags:
  - "problem:websites"
order: "zw"
created: "2026-12-12T01:40:30Z"
updated: "2026-12-12T01:40:30Z"
problem: "70h0mapmzs"
solutions: ["hzjad5z476"]
tasks: ["47d83tww56", "dkcvyfm818"]
---

## Problem

### Summary

Sometimes I need quick access to a website that relates to a project or documentation.

## Implemented

### Embed Websites

#### Summary

Allow embedding a website directly into a page section using code sections. Need support for defining height in pixels (px) or percentage of window height (vh) - width should be 100% of container.

```web:https://google.com:80vh
Placeholder text explaining website/link
```

- Need to make sure websites cannot access Task Proxy application.
- Display should have a Reset button to restore url to original link in case users get sent to different site or undesired page and don't know how to get back.

## Done (2026-12-10, Claude)

```` ```web:<address>:<height> ```` blocks show the website in the page's isolated web view (no IPC or initialization script, no `file:` or custom schemes, its own data folder per project and environment, downloads and permissions refused, new windows in the browser; Task Proxy's local servers need tokens a site can't know). The height is `px` or `vh` of the window (480 points when none is given; a last part without a unit is the address's port), the width is the segment's, and the block's text shows above the site as its explanation, and with **Load Website** while the project doesn't show the web yet. Every website's bar, `taskproxy-website` blocks included, has **Reset** (the house icon) back to the block's address. Help's Page Help (Markdown tab) documents it.

Found and fixed on the way: an address typed as `javascript:alert(1)` or `data:...` was turned into `https://javascript:alert(1)`; it's now refused.

## To check

- In a page, add a segment with:

  ````
  ```web:https://example.com:60vh
  What this site is for.
  ```
  ````

  It shows the text, then (after **Load Website** in an untrusted project) the site at 60% of the window's height. Resize the window: the height follows it.
- Follow a link in the site, then **Reset**: it goes back to the block's address.
- `web:localhost:3000:600px` loads `http://localhost:3000` at 600 points.

#### Tasks

- **web: blocks: a website in a page at a height in px or vh** (Done): A fenced block opened with `web:<url>:<height>` shows the website in the page's isolated web view, the width of its container and the height given in px or vh (of the window); the block's text shows with it as its explanation, and in its place while it isn't loaded.
- **Reset a website to its first address** (Done): A Reset button on a website's bar (both `web:` and `taskproxy-website` blocks) loads the address the block gives, for when a link took it somewhere else. Help and pages updated.
