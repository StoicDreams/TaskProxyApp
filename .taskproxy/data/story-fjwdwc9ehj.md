---
id: "fjwdwc9ehj"
type: "story"
name: "A local https website in a page shows only a certificate error"
tags:
  - "problem:a-local-https-website-in-a-page-shows-only-a-certificate-error"
order: "rX0Vb"
created: "2026-12-14T21:35:09Z"
updated: "2026-12-14T21:35:09Z"
problem: "z5v744vwt9"
solutions: ["btsnh6mbg2"]
tasks: ["t1sl0calh0"]
---

## Problem

### Summary

On Linux, a website block for a site on `https://localhost` shows only "Unacceptable TLS certificate", with no way on, because the system doesn't trust the development certificate.

### Who

Anyone on Linux showing a site they're developing in a page.

### How

1. Run a site locally over https with a development certificate.
2. Open a page with a website block for its address.

## Implemented

### Accept a certificate of its own from a site on this computer

#### Summary

A site on this computer itself (`localhost`, a name ending in `.localhost`, or a loopback address) shows with its own certificate. Every other site's must still be trusted.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Websites in pages show local https sites with a development certificate** (Done): Accept the certificates of this computer's own sites in page websites on Linux.
