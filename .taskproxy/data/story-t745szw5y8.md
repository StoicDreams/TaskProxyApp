---
id: "t745szw5y8"
type: "story"
name: "Computers refuse each other without saying why"
tags:
  - "problem:computers-refuse-each-other-without-saying-why"
order: "zzzZd"
created: "2026-12-10T04:45:50Z"
updated: "2026-12-10T04:45:50Z"
problem: "peerrefus01"
solutions: ["peerrefus02"]
tasks: ["peerrefus03"]
---

## Problem

### Summary

Two computers on different versions of Task Proxy refused each other. The one asking said someone there could allow it to ask again, and the one refusing said nothing.

## Implemented

### Say why a connection was refused

#### Summary

The refusing computer raises an alert with the reason; the asking one names the usual causes (versions, clocks) and points to that alert.

#### Tasks

- **Alert on a refused offer and name the causes on the asking computer** (Done): (2026-12-09, Claude.) `service::answer_with` raises a warning notice (`refusal_notice`) when an offer fails its checks or its connection can't be set up; Your Computers' refused text names different versions and clocks. Test `a_refused_offer_is_said_with_its_reason_on_the_computer_refusing_it`; help updated.
