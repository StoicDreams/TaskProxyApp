---
id: "xr7ezvt5n8"
type: "task"
name: "Carry GLib's TLS module in the AppImage and use it"
tags:
  - "status:in-review"
  - "solution:put-glib-s-tls-module-in-the-appimage"
order: "rX0Vf"
created: "2026-12-15T10:32:45Z"
updated: "2026-12-15T10:32:45Z"
---

## Summary

Copy the module when the AppImage is made, and tell GLib where it is as the app starts.

## Notes

### Done

The AppImage is made with the module and the libraries only it needs, and isn't made at all if the module is missing. The button after a website's address, which opens it in the browser, is also all on the page now: the address field had pushed part of it off the edge.

### To check

Only an AppImage made by the release workflow shows the first two.

1. In the next release's AppImage, open a page with a website block for an https site: it loads.
2. Open a page with a website block for a local https site that is running: it loads too.
3. The button after the address shows whole, and opens the site in the browser.
