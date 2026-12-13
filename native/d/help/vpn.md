---
title: "VPN Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: VPN -->

- **Opening it**: Click **VPN** among the project's screens at the bottom of the navigation, or the shield in the title bar, which shows while the VPN is connected or connecting. A remote screen can't set up or connect the VPN: that's done on the computer's own screen.
- **What it is**: a VPN connection kept with the project that only Task Proxy uses. The rest of the computer never goes through it, and nothing on the computer changes: no network adapter, routes or DNS, and no admin rights.
- **Import Profile** (at the top right, or where the page says it has none yet): choose the `.ovpn` profile the AWS VPN Client (or another OpenVPN client) uses. It's kept encrypted on this computer, never in the project's files, since it holds certificates. Its name and what it holds show under **Profile** once imported. **Import Another Profile**, at the top right, replaces it, and **Remove Profile**, at the right of **Profile**, forgets it after asking.
- **Sign In**: type the **Username**, and under **Password from** choose the secret variable that holds the password (set it in Variables), or **Ask each time** to type it by **Connect**. When the VPN asks for a one-time code, a field for it shows by **Connect** (when the server asks for a code after the password, the code alone). What's typed there is sent once and forgotten, and forgotten too when another project opens. A profile that signs in with its certificate alone says so. **Save Sign In** keeps the username, the choice and the time below on this computer; until then a warning says there are changes that aren't saved, and **Revert** discards them.
- **Connecting**: it connects by itself when a database query needs it, or with **Connect**. It disconnects after the time unused chosen under **Disconnect when unused for** (5 minutes to 8 hours, or **Never**), or with **Disconnect**. When the server ends the session, the page says so and connects again when asked.
- **While connected** the page shows how long, this computer's address in the VPN, the routes it reaches (or everything) and its DNS servers, with the domains they answer for.

<!-- tab: Through the VPN -->

- **Database queries**: a query block's connection goes through the VPN when the VPN reaches its server: an address in its routes, or a name its DNS server knows. Names are looked up through the VPN's own DNS. Others go directly.
- **Port Forwards**: **Add Port Forward** (at the right of **Port Forwards**) makes an address on this computer, such as `127.0.0.1:15432`, that leads to a server through the VPN. Under **Leads to**, choose one of the project's database connections, or type a **Name**, **Host** and **Port**; the **Port on this computer** is suggested, and two forwards can't share one. **Save Forward** keeps it. Each forward is listed with its state and **Edit**; **Delete Forward**, in the Edit dialog beside **Cancel**, removes it after asking. Other tools (a SQL editor, or a script's `psql`) use the forward without the VPN being on for the whole computer. Forwards listen while the VPN is connected.
- **Also through it**: request blocks and SurrealDB connections whose host the VPN reaches.
- **Not yet through it**: log sources over SSH and scripts go directly. A script reaches a VPN server through a port forward.

<!-- tab: Profiles -->

- **Works with**: AWS Client VPN profiles that sign in with a username and password (Active Directory) or a client certificate, and OpenVPN servers set up the same way: UDP or TCP, `tls-crypt`, the AES-256-GCM cipher, and the certificates inside the profile.
- **Doesn't work with**: profiles that sign in through a browser (SAML, `auth-federate`), `tls-auth`, `tls-crypt-v2` or a static key (`secret`), other ciphers, HTTP or SOCKS proxies, a `tap` device, or certificates kept in separate files or in PKCS #12. Importing one says why.
- **Compression**: a server that only frames packets for compression (`comp-lzo no`, `compress stub`, `compress stub-v2`) works. One that really compresses is refused when connecting, and the page says so.

<!-- /tabs -->
