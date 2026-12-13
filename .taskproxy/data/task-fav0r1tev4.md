---
id: "fav0r1tev4"
type: "task"
name: "Favorites use the project's value of a variable the page has none for"
tags:
  - "status:in-review"
order: "rX0VZ"
created: "2026-12-13T17:00:00Z"
updated: "2026-12-13T17:00:00Z"
---

## Summary

A favorite page script ran with its own `$DryRun = $true` though the project sets DryRun to false: once the Variables panel had been open, the page's unset variables were sent as empty values, which hid the project's.

## Done

Favorites are sent only the values the page really has. A page's scripts and requests show the newest values too, however quickly they are typed, and follow a project or global variable changed. Favorites and the bottom bar's tooltips show the script filled in as it would run now.

## To check

1. With DryRun false in the project's variables, open Variables on the script's page, then run the favorite: it runs with `$DryRun = $false`.
2. Hover the favorite, and choose it in Favorites: both show that same script.
