---
id: "56hfbpmhx0"
type: "problem"
name: "Signing in to a website shown in a page fails"
tags: []
order: "rX0Vz"
created: "2026-12-18T23:30:00Z"
updated: "2026-12-18T23:30:00Z"
---

## Summary

Signing in to a website shown in a page says it couldn't sign me in, though the same sign-in works in my browser. Sites that sign in through an API on another domain never stay signed in.

## Who

Anyone using a site in a page that signs in through another domain, such as the Stoic Dreams sign-in for Task Story, on Linux.

## How

1. Add a `web:https://www.stoicdreams.com/signin?domain=www.taskstory.com` block to a page.
2. Sign in with a working account: "An issue occurred signing you in" shows.
