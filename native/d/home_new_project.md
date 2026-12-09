---
title: "Add Your First Project"
subtitle: "Link Task Proxy to your project folder"
---

## Let's Connect Your First Project

<!-- segment -->

Great! Your security key is set. Now, let's tell Task Proxy where your first project lives on your computer.

<!-- segment -->

```taskproxy-app
add-project
```

<!-- segment -->

### Understanding Project References

<!-- segment -->

* **What it is:** A Project Reference links Task Proxy to a specific folder on your machine. We recommend using the main root folder of your code repository (e.g., the folder containing your `.git` or `.svn` directory).
* **What happens:** Task Proxy keeps a project's pages, navigation and variable definitions in a `.taskproxy` folder inside your chosen project folder, made when first needed.
  * This `.taskproxy` folder stores project-specific configurations, scripts, documentation links, and *default* variable values managed by Task Proxy.
  * Sensitive variable values (your 'secrets') are **not** stored here; they remain encrypted using the security key you just created and are stored securely elsewhere.
* **Default Values:** You can set non-sensitive default values for variables within the `.taskproxy` data. These are useful for settings common across a team but can be overridden locally (as secrets) if needed. Never store sensitive information as a default value.
* **Existing Projects:** If you select a folder that already contains a `.taskproxy` subfolder, Task Proxy will load the existing project data.

<!-- segment -->

> [!NOTE]
> You are using an early version of Task Proxy. Project management features may change.

<!-- segment -->

### Change or remove your key

<!-- segment -->

If you were expecting projects to be loaded but none were, you may have entered the wrong key. You can try entering a different key here.

> [!CAUTION]
> With a new key, what was saved with an old key can't be read. It is set aside, not erased, and comes back if you enter that key again.

<!-- segment -->

```taskproxy-app
security-key-setter
```

<!-- segment -->

## Application Updates

<!-- segment -->

```taskproxy-app
update-manager
```
