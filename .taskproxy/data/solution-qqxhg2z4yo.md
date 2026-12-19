---
id: "qqxhg2z4yo"
type: "solution"
name: "An empty field takes the variable of its name, and the row shows where the value came from and the value"
tags:
  - "status:in-review"
  - "problem:sql-block-fields-don-t-use-page-project-and-global-variables-on-their-own"
order: "rX0W3"
created: "2026-12-19T04:00:00Z"
updated: "2026-12-19T06:00:00Z"
---

## Summary

Each value's line is `name:`, a field, then the value. The field starts empty and 10 characters wide, growing as text is typed; a value of several lines, or a narrow pane, gives the field the whole width. With something typed, that's the value, and it shows only in the field. Left empty, it's the variable of its name, found by the one lookup every page block, script, message and setting now uses: the Page one, else the Project one, else the Global one, each with a value (a name written exactly so comes before one spelled alike in an earlier scope), else the block's example; **No value** when there's none. The value shows in full when short, or as `som***com` when longer, with the variable it came from in its tooltip. A field kept linked under the old design is treated as empty.

## Testing

1. Open a Databases page with an email input at the top and a block using `{email}`: the line reads `email: [field] value` on one line, with the page's email after the field.
2. Clear the page input: the project's or global email shows, else the example or No value. Point at the value to see where it came from.
3. Type in the field: it grows as you type, the value after it goes away, and Run uses what's typed.
4. Press Enter in a field: it takes the whole width and stays focused.
5. Narrow the pane below 400 points: the name, field and value each take their own line.
