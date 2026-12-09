---
id: "t4w8n2k6fd"
type: "problem"
name: "A small team's case for Task Proxy"
tags: []
order: "y"
created: "2026-12-04T18:00:00Z"
updated: "2026-12-09T03:56:21Z"
---

## Summary

A team's feedback (2026-12-04), which several of the other items answer.

**What this means for Task Proxy:** each idea below has to win one job on its own, next to the tools a team already uses, with nothing to move first. Each says how many steps it saves, since that is the case a team member makes for it.

## Who

A developer on a small team had trouble seeing where Task Proxy fits. Their team already has:

- VS Code with GitLens, Codex, auto-minify and other extensions;
- GitKraken, linked to Azure DevOps, with AI commit messages;
- Azure DevOps for repos, backlog and sprints, and deployment pipelines;
- MobaXterm for terminals;
- a shared OneNote notebook for all system documentation.

## What

The jobs still done by hand, and so the way in:

- checking logs, without working in a terminal;
- keeping documentation up to date;
- linking a commit to a TDX (TeamDynamix) support ticket.

## Where

**More about their system (follow-up):**

- It is one large ColdFusion application. Many apps and hundreds of forms share one submission handler, uploads, user access, payments, workflows, emails and reporting.
- An admin generated from the ORM manages every record.
- Logs go to ColdFusion's standard logs (application, exception, mailsent, and others). A newer logging layer tags each entry with the app and form it came from.
- The ColdFusion Performance Monitoring Toolset is set up, but isn't fully adopted, and keeping access to it has been hard.
- Their ideal for logs is reports in the admin, built from the logs, rather than a feed of raw entries. They also want a search that answers whether and when something happened, such as whether an email went to a given person, or everyone who was emailed in a time frame.
- Task Proxy acting as the middleman between the logs and an admin view could help.
- Context switching is their biggest cost. Anything that cuts it is welcome.

## Why

The team's rule is "if it ain't critically broken, don't fix it", and it has no time to adopt a new tool all at once. A tool that does what theirs already do gets dismissed. A tool that does one of their jobs **better and in fewer steps** has a case.
