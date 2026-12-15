---
id: "ab3vwbu4l7"
type: "solution"
name: "Keep logins for websites, and fill them in on a click"
tags:
  - "status:in-review"
  - "problem:signing-in-to-a-website-in-a-page-means-copying-each-credential"
order: "rX0Vm"
created: "2026-12-15T18:40:00Z"
updated: "2026-12-15T18:40:00Z"
---

## Summary

A key button beside each website's address lists the logins saved for that exact address. Choosing one fills in its username and password. **Save Login…** keeps what's typed on the page. A login's password is its own or a variable's, and a login can be for one environment only. Nothing is filled without a click.

## Testing

1. Open a page with a site you sign in to, and type your username and password into it.
2. Choose the key button, then **Save Login…**: the dialog has both. Save it.
3. Reload the site, choose the key button, then the login: both fields are filled. Press the site's own sign-in button: it signs in.
4. Choose **Edit Login**, then the login, and choose a secret variable under **Password from**. Save it, and fill it in again.
5. Set **Offered in** to another environment: it's no longer listed to fill, but is under **Edit Login**.
6. Open a site at another address or port: the login isn't listed.
