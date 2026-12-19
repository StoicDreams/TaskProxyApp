---
id: "txj9fwxx6g"
type: "solution"
name: "Click again when a widget moves in the frame it's pressed"
tags:
  - "status:in-review"
  - "problem:publish-fails-now-and-then-on-the-remove-browser-test"
order: "rX0W1"
created: "2026-12-19T03:00:00Z"
updated: "2026-12-19T03:00:00Z"
---

## Summary

The Your Computers answer ("Sign in to your Stoic Dreams account first") sometimes landed in the very frame the test pressed or let go of Remove, moving Remove 43 points down, so the click was lost.

- **FabricUI's test harness:** `click`, `click_label` and `right_click` check that the press landed on the widget, and that letting go clicked something. When what arrived moved the widget from under the press, the button is let go outside the window, so nothing is clicked; when it moved as the button was let go and nothing was clicked; either way the widget is aimed at and clicked again, as a person would. Before, a widget drawn where it had been could even take the click. Every test using the harness gets this, in every repo, once FabricUI is published.
- **The test itself:** it waits for the screen's background work to land before clicking, so it passes on CI with the FabricUI on crates.io now.

## Testing

1. In FabricUI, run `harness::tests::a_widget_moved_in_the_frame_its_pressed_is_clicked_where_it_went`.
2. Publish FabricUI, then Task Proxy, and check CI passes.
