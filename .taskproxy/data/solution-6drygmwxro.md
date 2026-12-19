---
id: "6drygmwxro"
type: "solution"
name: "Give each SQL block's values fields, typed or linked to a variable"
tags:
  - "status:in-review"
  - "problem:sql-helpers-on-my-pages-need-editing-before-each-run"
order: "rX0Wm"
created: "2026-12-19T00:30:00Z"
updated: "2026-12-19T02:00:00Z"
---

## Summary

Each value a `sql` or `taskproxy-query` block uses has a field of its own under the block, as a Run Before Commit script's parameters do: `{name}` or `{name = 'example'}` (sent as a parameter), and in a PostgreSQL `DO` block each `DECLARE` line set to a plain value (put in as quoted text; a `--` comment after it is the field's tooltip). A field's **Source** is **Typed** (on as many lines as it needs, for an address or a note) or a **Page**, **Project** or **Global** variable picked from that scope's list, with **No value** shown when the one linked has none. A field not set yet links itself to the variable of its name (`v_email` finds `email`), so a `taskproxy-input` at the top of a page fills every block, and otherwise starts with its example. What's set is kept for the block with the project on this computer. The Databases project's pages use them now.

## Testing

1. Open the Databases project's **Look Up an Account** page, type an email in its input, and run a few blocks: each runs for that account without editing the page.
2. Under one block, switch a field's **Source** to **Typed**, type another value, and run it.
3. Link a field to a Project variable, then a Global one, and run it; link one to a variable with no value and check **No value** shows and the run says so.
4. On **Subscription Benefits**, fill in **Grant Benefits to an Account**'s fields (hover one for its help) and run it on a test account; try a value with a quote in it.
5. On **Companies and Domains**, type a postal address on two lines in **Set a company's postal address**'s field and run it on a test company; its newsletter footer shows both lines.
6. Restart Task Proxy and check the fields kept what you set.
