---
id: "f1gitrp1p"
type: "problem"
name: "Recording the website videos fails on the Repo list"
tags:
  - "bug"
order: "zzXx"
created: "2027-01-02T03:00:00Z"
updated: "2027-01-02T03:00:00Z"
---

## Summary

The `git-repos` loop stops with `No ComboBox "Repo" showed`, which fails the whole run after half an hour. Which one failed is hard to find among the others.

## Who

Whoever publishes the website's media.

## How

Run `./PowerShell/screenshots.ps1 -Only git-repos`.
