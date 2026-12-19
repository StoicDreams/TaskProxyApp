---
id: "yc65w51qhs"
type: "solution"
name: "Let websites in pages keep cookies from the sites they sign in through"
tags:
  - "status:in-review"
  - "problem:signing-in-to-a-website-shown-in-a-page-fails"
order: "rX0Vz"
created: "2026-12-18T23:30:00Z"
updated: "2026-12-18T23:30:00Z"
---

## Summary

A website in a page keeps the cookies its requests to another site set, as Chrome and Edge do. Before, on Linux, it refused them, so a site signing in through its own API on another domain (www.stoicdreams.com through api.myfi.ws) was told the sign-in worked, then found no session. Each website's cookies are still its project's (and environment's) own, apart from your browser's. HTML previews keep none.

## Testing

1. Add a `web:https://www.stoicdreams.com/signin?domain=www.taskstory.com` block to a page.
2. Sign in: it goes on to approve the site instead of showing "An issue occurred signing you in".
3. Restart Task Proxy and check the site still shows you signed in.
