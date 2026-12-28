---
id: "mrqq3rgxqc"
type: "story"
name: "Https websites don't load in the Linux AppImage"
tags:
  - "bug"
  - "problem:https-websites-don-t-load-in-the-linux-appimage"
order: "rX0Vf"
created: "2026-12-28T16:48:19Z"
updated: "2026-12-28T16:48:19Z"
problem: "714s1v1e1c"
solutions: ["rj95b6ctf3"]
tasks: ["xr7ezvt5n8"]
---

## Problem

### Summary

A website in a page shows only "TLS support is not available" when Task Proxy runs from its AppImage. Every https site does this, whatever its certificate.

### Who

Anyone on Linux using the AppImage.

### How

1. Run Task Proxy from its AppImage.
2. Open a page with a website block for any https address.

## Implemented

### Put GLib's TLS module in the AppImage

#### Summary

GLib, which the AppImage carries a copy of, does TLS in a separate module that it looks for in Ubuntu's folders. The AppImage didn't hold it. Copy the module and its libraries into the AppImage, and have the app point GLib at it.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Carry GLib's TLS module in the AppImage and use it** (Done): Copy the module when the AppImage is made, and tell GLib where it is as the app starts.
