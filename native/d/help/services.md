---
title: "Services Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Services -->

- **Opening it**: Click **Services** among the project's screens at the bottom of the navigation.
- **Running them**: **Start All** (at the right, above the services) starts every service, each once those it waits for are healthy; **Stop All** stops them. Each has its own **Start …** or **Stop …**, **Edit**, and **Show … Output**, which opens its terminal in Terminals. There, lines that read as errors (`ERROR`, `fatal`, an exception, a panic, `failed`) are marked in red behind the text, so they stand out from the rest of its output.
- **States**: **Starting** until its health check answers, then **Healthy**; **Failing** when its check stops answering, its port is taken (with what holds it), or it stopped on its own; **Stopped** once stopped. Above them, how many are healthy. Failing services are added to the Tools button's count, whichever screen is open.
- **Starting the day**: **Start them when this project opens** starts them whenever the project opens on this computer, and stops them when another project opens. It's kept on this computer only.
- **Restarting**: A service with **Start it again when it stops on its own** (`restart`) is started again when it stops on its own, up to three times a minute.
- **Trusted projects**: Services run only once the project is trusted, as its scripts do. Where it isn't yet, you're asked to trust it, and what you asked for goes ahead once you do. In a protected environment you're asked before they start.

<!-- tab: Listing Services -->

- **Add Service** (at the top right), or **Edit** on one, opens a dialog of choices; **Save Service** is at the right, **Cancel** and **Delete Service** (asked first) at the left. The dialog stays open until the service is saved, saying why when it couldn't be. A Docker Compose file's services are its own and have no **Edit**. With none listed yet, the page says what services are, with **Add Service**.
- **What starts it**: **A script of the project**, found among its `.ps1` files (named after it until you name it), or **A command**, typed.
- **Port it listens on**: none, one of the ports development servers use most (3000, 5000, 5173, 8080 and the like), or **Another port**, which asks for its number.
- **Healthy when**: it's running (or its port opens); **An address answers** (with **Use http://localhost:…/** offered from its port); **A line in its output**; or **Another port opens**.
- **Waits for**: **After …** for each of the project's other services; each chosen shows as a chip, removed with its ×.
- **Start it again when it stops on its own**: restarts it, up to three times a minute.
- **Where**: `.taskproxy/services.json`, committed with the project, so the team shares them. **Open services.json**, at the top right, opens it in Files once it exists.
- **Save conflicts**: When `.taskproxy/services.json` changed since the page read it (a pull, a teammate, another screen), **Save Service** doesn't write over it: the dialog stays open, saying so, with what you chose. **Reload** (asked first) closes the dialog and reads the file again, your change dropped; **Save Anyway** (at the right) writes your change over it. A delete refused the same way is said under the header, with the same two buttons.
- **A service**: its `id` and `name`, and `run`: a `.ps1` of the project or a command, run in PowerShell in the project's folder, as `npm run dev` or `docker compose up db`.
- **Its port**: `port`, said before starting when something else holds it, and its health check when no other is set.
- **Its health**: `health` with a `url` that answers, a `port` that opens, or a `line` its output prints (as `"line": "Listening on"`). With none, it's healthy while it runs.
- **Docker Compose**: A `compose.yaml` (or `docker-compose.yml`) in the project's folder adds its services, each started with `docker compose up` and its name, after those it `depends_on`, healthy once the first port it publishes opens. Leave them out with `"compose": false` beside `"services"`.
- **Order**: `after`, the ids of the services it waits for, as `"after": ["db"]`.
- **With the AI Guide**: the **Guide** in Tools' **AI** tab (or **{key:ai.guide}**) offers **Suggest the project's services** here: AI reads the project's compose file, `package.json` scripts, Procfile, scripts and config with ports (secret values masked), and proposes services with what starts them, their port, health check and order. They show in a dialog, new and changed ones checked with why; only those you leave checked are saved, with **Apply**.

<!-- /tabs -->
