---
id: "al3rtssol1"
type: "solution"
name: "Pop alerts up at the page's bottom right, above the title bar"
tags:
  - "status:in-review"
  - "problem:an-alert-covers-the-button-at-a-page-s-top-right"
order: "rX0WL"
created: "2026-12-21T23:30:00Z"
updated: "2026-12-21T23:30:00Z"
---

## Summary

Alerts now pop up at the page's bottom right, whether the title bar is along the top or the bottom. They stay above the title bar, the **Help** button and the logo, and beside the Tools drawer when it's open over the page. When the drawer leaves no room beside it, they wait until it closes rather than cover it.

## Testing

1. Get an alert, such as by opening a project whose files show requirements Setup doesn't list: it shows at the bottom right, above the title bar and **Help**.
2. Go to **Triggers** while it shows: **Add Trigger** can be clicked, and so can **Tools** and **Help**.
3. Move the title bar to the top in Tools' **Settings**: alerts still show at the bottom right.
4. Make the window narrow and open Tools while an alert shows: the alert never covers the drawer, and shows again once Tools closes.
