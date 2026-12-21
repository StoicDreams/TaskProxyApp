---
id: "z9cg43neml"
type: "solution"
name: "Publish the MSI again, and update a copy installed for everyone with the MSI"
tags:
  - "status:in-review"
  - "problem:the-windows-msi-installer-is-missing-and-an-app-installed-with-it-starts-the-old-version-after-updating"
order: "rX0WC"
created: "2026-12-20T17:00:00Z"
updated: "2026-12-21T15:10:00Z"
---

## Summary

Each release publishes the MSI again beside the EXE installer, and signs it as an update. The CDN's update list now has a Windows entry for each installer. A copy installed in Program Files updates with the MSI, through Windows' own installer, which asks Windows' permission and starts Task Proxy again once it's done. A copy installed in the person's own folder updates with the EXE, as before.

The Windows build now asks cargo-packager for the MSI by name. It makes only the EXE installer unless asked, so the first build after this change stopped at collecting the bundles, with no MSI to find.

A server that already has both copies still needs one of them removed by hand.

## Testing

1. After the next release, open taskproxy.com's downloads: both the Windows x64 MSI Installer and the EXE Installer are listed.
2. On a computer with Task Proxy installed by the MSI, check for updates and install one: Windows' installer runs, and Task Proxy opens at the new version.
3. Close it and start it from its shortcut: the new version opens.
