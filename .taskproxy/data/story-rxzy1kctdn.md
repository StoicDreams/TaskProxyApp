---
id: "rxzy1kctdn"
type: "story"
name: "Code highlighting depends on an unmaintained library"
tags:
  - "problem:code-highlighting-depends-on-an-unmaintained-library"
order: "rX0VY"
created: "2026-12-14T21:33:05Z"
updated: "2026-12-14T21:33:05Z"
problem: "ez9qhtwg7t"
solutions: ["t3wt392seq"]
tasks: ["f4br1chl1t"]
---

## Problem

### Summary

The highlighter Task Proxy uses, syntect, reads its syntaxes with yaml-rust, which is no longer maintained (RUSTSEC-2024-0320), and no release of it has moved off. A fault found in it wouldn't be fixed.

### Who

Everyone using Task Proxy, and whoever answers for its dependencies.

## Implemented

### Highlight with our own engine, Fabric Highlighter

#### Summary

Build the highlighter as a shared library of our own: its regex engine, YAML reader, Sublime syntax engine and bundled syntaxes. Task Proxy then drops syntect, two-face, yaml-rust and fancy-regex.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Highlight with our own engine (Fabric Highlighter) in place of syntect** (Done): Move Task Proxy's highlighting and its OpenAPI reading onto Fabric Highlighter's crates.
