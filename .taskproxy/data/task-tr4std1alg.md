---
id: "tr4std1alg"
type: "task"
name: "Ask to trust a project in a dialog wherever something needs it trusted"
tags:
  - "status:in-review"
order: "rX0VZ"
created: "2026-12-12T22:00:00Z"
updated: "2026-12-12T22:00:00Z"
---

## Summary

A screen refusing to run because the project isn't trusted showed only an alert ("Trust … before running its scripts"), or told you to run one of its scripts to trust it, with no way to act on it.

## Done

Every screen that runs the project's own code now asks in one dialog, **Trust This Project?**, naming the project, with **Cancel** at the left and **Trust Project** at the right. Trusting it does what you asked for at once: Tests' **Find Tests** and runs, Servers' commands, Services' **Start** and **Stop**, Dependencies' updates, Parts' scripts, a page's query blocks (**Run Query**, **Tables**) and request blocks (**Send**), Triggers' **Run Now**, Agents' **Run**, and Setup's install and configure steps from the project's own files, which were disabled before. Agents and Triggers show **Trust Project…** beside their "run only in a trusted project" note. The dialog asks only while the open project isn't trusted: a refusal naming another project (a favorite's) is said as it is, and that message now points to Favorites, which asks to trust it. The help pages say so.

## To check

1. Open a project you haven't trusted, then Tests: **Find Tests** asks to trust it; **Cancel** leaves it untrusted, **Trust Project** trusts it and finds the tests.
2. In another untrusted project, Setup: a step from the project's own setup file asks to trust it, then runs in Terminals.
3. Agents and Triggers in an untrusted project: **Trust Project…** beside the note asks, and the note goes once it's trusted.
4. A page with a query or request block in an untrusted project: **Run Query** or **Send** asks, then runs once trusted.
