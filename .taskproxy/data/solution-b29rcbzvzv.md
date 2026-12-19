---
id: "b29rcbzvzv"
type: "solution"
name: "Offer the language server's own fixes, and keep Fix with AI to the one problem"
tags:
  - "status:in-review"
  - "problem:problems-in-files-can-only-be-fixed-with-ai-one-whole-file-at-a-time"
order: "rX0W2"
created: "2026-12-19T02:00:00Z"
updated: "2026-12-19T02:00:00Z"
---

## Summary

Each problem the file's language server can fix has a **Fix** button (its tooltip says what it does), and each file whose server offers fixing everything at once (Biome's and ESLint's Fix All) has **Fix All** beside its name. They ask the server for its code actions, only those with edits Task Proxy can show, and put the edits in the file unsaved, for checking; edits for text changed meanwhile aren't made. **Fix with AI** now asks the AI to fix only that problem and change nothing else, and **Fix All with AI** beside a file's name asks it to fix all of that file's problems.

## Testing

1. Open a JavaScript or TypeScript file in a project set up with Biome, with a `let` never reassigned and an unused variable.
2. Under Problems, point at **Fix** beside a problem, click it, and check only that problem changed, unsaved.
3. Click **Fix All** beside the file's name and check the server's fixes went in.
4. Click **Fix with AI** beside one problem and check the draft changes only that problem; then try **Fix All with AI**.
