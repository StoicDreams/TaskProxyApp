---
id: "50qjt9qj1f"
type: "story"
name: "Signing in to a website in a page means copying each credential"
tags:
  - "problem:signing-in-to-a-website-in-a-page-means-copying-each-credential"
order: "rX0Vm"
created: "2026-12-28T16:49:30Z"
updated: "2026-12-28T16:49:30Z"
problem: "096xvxx8f4"
solutions: ["ab3vwbu4l7"]
tasks: ["361p1s93ti"]
---

## Problem

### Summary

Usernames and passwords for websites shown in pages are kept as variables, then copied and pasted into the site one field at a time, each time it asks to sign in.

### Who

Anyone signing in to their own sites or dashboards from a project's pages, above all with several accounts or environments.

### How

1. Open a page with a website that asks to sign in.
2. Open Variables, copy the username, and paste it into the site.
3. Do the same for the password.

## Implemented

### Keep logins for websites, and fill them in on a click

#### Summary

A key button beside each website's address lists the logins saved for that exact address. Choosing one fills in its username and password. **Save Login…** keeps what's typed on the page. A login's password is its own or a variable's, and a login can be for one environment only. Nothing is filled without a click.

#### Testing

1. Open a page with a site you sign in to, and type your username and password into it.
2. Choose the key button, then **Save Login…**: the dialog has both. Save it.
3. Reload the site, choose the key button, then the login: both fields are filled. Press the site's own sign-in button: it signs in.
4. Choose **Edit Login**, then the login, and choose a secret variable under **Password from**. Save it, and fill it in again.
5. Set **Offered in** to another environment: it's no longer listed to fill, but is under **Edit Login**.
6. Open a site at another address or port: the login isn't listed.

#### Tasks

- **Build website logins, first version** (Done): The key button and its menu, the dialogs, the logins kept encrypted on this computer, and filling and reading a site's sign-in fields.
