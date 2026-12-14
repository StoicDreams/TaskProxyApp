---
id: "8186t4bzzg"
type: "story"
name: "A favorite script ignores the project's value of a variable"
tags:
  - "problem:a-favorite-script-ignores-the-project-s-value-of-a-variable"
order: "rX0VZ"
created: "2026-12-14T21:33:31Z"
updated: "2026-12-14T21:33:31Z"
problem: "bmsgqcadey"
solutions: ["cjf8sk7sqk"]
tasks: ["fav0r1tev4"]
---

## Problem

### Summary

A favorite page script ran with its own `$DryRun = $true` though the project sets DryRun to false, and nothing showed why.

### Who

Anyone running a page's script as a favorite, with a value set in the project's variables.

### How

1. Set a variable in the project that a page's script also has a default for.
2. Open the Variables panel on that page.
3. Run the script as a favorite.

## Implemented

### Send favorites only the values a page really has

#### Summary

A page's unset variables were sent as empty values, which hid the project's. Leave them out, keep every value shown up to date, and show the script filled in as it would run now.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Favorites use the project's value of a variable the page has none for** (Done): Leave unset variables out of what favorites are sent, and show the filled-in script in Favorites and its tooltips.
