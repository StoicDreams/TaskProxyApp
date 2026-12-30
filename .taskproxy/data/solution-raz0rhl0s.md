---
id: "raz0rhl0s"
type: "solution"
name: "Highlight Razor files with a syntax of our own"
tags:
  - "status:in-review"
  - "problem:razor-files-are-plain-text-in-files"
order: "zzXS"
created: "2026-12-30T18:00:00Z"
updated: "2026-12-30T18:00:00Z"
---

## Summary

Fabric Syntax has a Razor syntax. Markup, Razor's `@` directives and expressions, and the C# between them are each highlighted, wherever Files or a page shows Razor code.

## Testing

1. Open a `.razor` file in Files: tags, attributes, `@if` and the C# in `@code` have colors of their own.
2. Check a component with markup inside `@foreach` and `@if` blocks: the C# after the markup is still highlighted as C#.
3. Open a `.cshtml` file, and one with a `<script>` or `<style>` in it.
4. Write a code block marked `razor` on a page: it's highlighted too.
