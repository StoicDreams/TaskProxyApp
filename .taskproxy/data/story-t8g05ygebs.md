---
id: "t8g05ygebs"
type: "story"
name: "Files: errors and warnings out of view can't be seen"
tags:
  - "problem:files-errors-and-warnings-out-of-view-can-t-be-seen"
order: "zV"
created: "2026-12-12T01:37:26Z"
updated: "2026-12-12T01:37:26Z"
problem: "p6v9d4h7ts"
solutions: ["6j6a1hchn5"]
tasks: ["zgtg4zcqrd", "dvg1512yoq", "y69evhtzmp"]
---

## Problem

### Summary

The code editor draws a language server's diagnostics as squiggles and Files lists them under Problems, but the scrollbar shows only its thumb. The plan had a mark for each error and warning in the scrollbar's place, at its line's height in the whole file, coloured by severity, so a long file's problems can be seen and reached without scrolling through it.

### Who

Anyone editing a long file in Files with a language pack installed.

### What

Errors and warnings outside the lines in view can't be seen until scrolled to, or found in the Problems list.

### How

1. Open a long file with an error near its end, with its language server running.
2. The scrollbar shows nothing where the error is.

## Implemented

### Mark errors and warnings beside the scrollbar

#### Summary

Belongs in FabricUI's `CodeEditor` (`view.rs` draws the scrollbar), from the diagnostics it already holds: marks drawn per pixel row rather than per diagnostic so thousands cost the same as a few, a click on a mark going to its line, and the screen reader told the count. Fabric Creator's editor gets it too.

#### Notes

From the IDE Plan (retired 2026-12-08).

## To check

1. In Files, open a long file with a language server running and an error near its end: a red mark shows beside the scrollbar at about its place in the file, warnings in their colour.
2. Click the mark: the caret goes to the error's line, scrolled to the middle of the editor.
3. Drag the thumb from the scrollbar's left half: it still scrolls as before.
4. Rest the pointer on a mark: the problem's message shows as a tooltip.
5. With a screen reader, find the button named by the count beside the editor and press it: the caret moves to the next problem each time.
6. FabricUI tests: `widgets::code_editor::view::tests::scroll_marks_are_one_for_each_pixel_row_holding_errors_or_warnings`, `errors_and_warnings_are_marked_beside_the_scrollbar_and_a_click_on_one_goes_to_its_line`, `a_screen_readers_click_on_the_marks_goes_to_the_next_problem_after_the_caret`, `thousands_of_problems_draw_no_more_marks_than_the_bar_has_pixel_rows`, `problems_are_counted_for_a_screen_reader`.

#### Tasks

- **Marks for each pixel row beside the code editor's scrollbar** (Done): (2026-12-10, Claude.) FabricUI's `CodeEditor` (`view.rs`: `scroll_marks`, `mark_rects`) puts its errors and warnings on the scrollbar's pixel rows, at their rows' height in the whole text (folded and wrapped rows counted), the most serious in each pixel row, those next to each other of one colour drawn as one: never more than the bar has pixel rows, however many diagnostics. Drawn over the right half of the bar, so the thumb shows beside them. Info and hints aren't marked.
- **A click on a mark goes to its line; a screen reader hears the count** (Done): (2026-12-10, Claude.) A press on a mark puts the caret at the first problem in it and scrolls its line to the middle, focusing the editor; the bar's left half still grabs the thumb. For screen readers the marks are a button named by the count ("2 errors, 1 warning") that goes to the next error or warning after the caret, round to the first. A mark under the resting pointer shows its message as a tooltip.
- **Fabric Creator's editor** (Done): (2026-12-10, Claude.) Fabric Creator has no code editor (it uses no `CodeEditor`, nor does Faryn), so there was nothing to wire: any editor built on FabricUI's `CodeEditor` gets the marks from its `set_diagnostics`, as Task Proxy's Files does.
