---
id: "dbjknnae1m"
type: "solution"
name: "A Webhooks tool that catches requests and sends them on"
tags:
  - "status:concept"
  - "problem:testing-a-webhook-needs-a-tunnel-and-another-service"
order: "wc0V"
created: "2026-12-09T03:56:09Z"
updated: "2026-12-09T03:56:09Z"
---

## Summary

A Webhooks tool that catches requests, shows them, and sends them on to the local dev server.

- **Catching:** a local address for each project, and through a relay with a fixed public address when the sender must reach this computer from the internet.
- **Showing:** each request's method, headers and body, formatted as JSON or form data, with its signature checked against the secret kept for that sender.
- **Sending on:** forwarded to the dev server as it arrives, and sent again with a button after a code change, with the response shown beside it.
- **Saving:** a request saved as a Requests in pages block, so it becomes a test anyone on the team can run.

**Steps saved:** no tunnel to start and no event to trigger again in another service for each try.

## Notes

**Builds on:** Requests in pages, secret variables, and Project services for the dev server's address. The relay is a service of its own, which needs care about what it may receive and keep.
