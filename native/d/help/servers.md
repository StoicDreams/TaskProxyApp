---
title: "Servers Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Servers -->

- **Opening it**: Click **Servers** among the project's screens at the bottom of the navigation.
- **A server** is one you connect to over SSH, with the commands you run there often as buttons: restarting a service, clearing a cache, checking disk space, deploying by hand. Each is a card with its name, its address, **Edit**, and its commands. With none yet, the page says what servers are for, with **Add Server**.
- **Running a command**: Click its button. It runs with `ssh` in Terminals, named as the server and the command, where its output is kept with the project's runs. A password, a key's passphrase or `sudo` is answered there. Hover over a button to see what it runs. Terminals opens on it.
- **Trusted projects only**: Commands run only once the project is trusted, as its scripts do, and only the commands saved here. Where it isn't yet, you're asked to trust it, and what you asked for goes ahead once you do.
- **Protected environments**: When the project's active environment is protected, Task Proxy asks before a command runs on the server.

<!-- tab: Adding Servers -->

- **Add Server** (at the top right), or **Edit** on one, opens a dialog: its name, where it is, how it signs in, and its commands, which scroll. **Save Server** is at the right, **Cancel** at the left, and the buttons stay in sight.
- **Name**: What the server is called on its card, such as `Web 1`.
- **Host**: Choose one the project already names (its other servers', and the hosts of its database connections) from **A host the project knows**, or type another.
- **User**: Choose one the project's other servers use (**A user the project's servers use**), or type one; empty uses your SSH settings (`~/.ssh/config`).
- **Port**: **SSH's own** (22, or your SSH settings'), or **Another port**, which asks for its **Port number** (1 to 65535).
- **Key file**: **Choose a Key File on This Computer** opens your desktop's file dialog (in `~/.ssh`), or **Choose a Key File in the Project** finds one kept there. The key chosen shows as a chip with a button removing it. A path can also be typed in **Key file path**, naming the project's variables, as `~/.ssh/{ENVIRONMENT}.pem`. None chosen: your SSH agent and settings sign in. (Remote screens have no file dialog.)
- **Commands**: A row each, with its name (the button's) and the command, which the server's shell runs as written, such as `sudo systemctl restart web`. **Add Command** adds a row, and the trash button beside a row removes it. A server needs a name and a host to be saved.
- **Shared**: Servers are saved in `.taskproxy/servers.json`, committed with the project, so everyone working on it has the same buttons. Keep passwords out of it: use keys, or answer in Terminals.
- **Save conflicts**: When `.taskproxy/servers.json` changed since the page read it (a pull, a teammate, another screen), **Save Server** doesn't write over it: the dialog stays open, saying so, with what you chose. **Reload** (asked first) closes the dialog and reads the file again, your change dropped; **Save Anyway** (at the right) writes your change over it. A delete refused the same way is said under the header, with the same two buttons.
- **Delete Server** (in the dialog beside **Cancel**, when editing) removes it and its commands from the project after asking. Nothing on the server changes.

<!-- /tabs -->
