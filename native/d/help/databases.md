---
title: "Databases Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Databases -->

- **Opening it**: Click **Databases** among the project's screens at the bottom of the navigation.
- **A connection** is a database the project's pages can query: SQL Server, PostgreSQL, MySQL, SQLite or SurrealDB. Connections are saved in `.taskproxy/databases.json`, committed with the project, so the team shares them.
- **New Connection** (at the top right), or **Edit** on a connection's card, opens a dialog: give it a **Name** and choose its **Kind**, then where it is. Choose its server from **A saved server** (the project's Servers page) or type it in **Server**, then its **Port**: **The kind's own**, or **Another port** with its **Port number** (1 to 65535); then its **Database**, **User** and, for SurrealDB, **Namespace**. For SQLite choose one of the project's database files (`.db`, `.sqlite`, `.sqlite3`). **Save Connection** keeps it. With no connections yet, the page says what they are, with **New Connection**.
- **Each environment**: Turn on **A different database in each environment** to give Dev, Prod and the project's other environments each their own server, so the same query runs against whichever is active. Each connection's card lists where it is in each environment.
- **Encryption**: **When offered**, **Required** or **Off**. **Trust the server's own certificate** takes any certificate, such as one the server made itself, so turn it on only for a server you know is yours. Without it, a certificate that has expired, is for another name than the one in **Server**, or is from an issuer this computer doesn't know is refused, and **Test …** says which.
- **Passwords** are never written here. Under **Password from**, choose the variable that holds it (a secret variable, set in Variables), so each person keeps their own, or **No password**.
- **Test …** connects and says, under its button, how many tables it found, or why it couldn't. **Delete Connection** is in the Edit dialog, beside **Cancel**, and asks first: query blocks naming it stop working; the database itself is left as it is.
- **Save conflicts**: The connections are kept in `.taskproxy/databases.json`. When it changed since the page read it (a pull, a teammate, another screen), **Save Connection** doesn't write over it: the dialog stays open, saying so, with what you chose. **Reload** (asked first) closes the dialog and reads the file again, your change dropped; **Save Anyway** (at the right) writes your change over it. A delete refused the same way is said under the header, with the same two buttons.

<!-- tab: Query Blocks -->

- **On a page**: a `taskproxy-query` code block, with its title after a colon: ```` ```taskproxy-query:Recent orders ````. Its first lines may say `@connection Orders` (needed when the project has more than one), `@rows 500` (1000 by default) and `@timeout 60` (30 seconds by default); the SQL follows. A plain `sql` block runs the same way once the project has a connection: on the only one, or, when there are several and it names none, on the one chosen when it first runs, remembered for that block on this computer (its database button chooses another).
- **Values**: write `{CUSTOMER}`, without quotes, for a page variable or one of the project's or global values. It's sent to the database as a parameter, never pasted into the SQL, so a value can't change the query.
- **Above the block**: the connection and the active environment it runs in, and **Changes data** when it does. Its bar has **Run Query**, **Tables**, **Write with AI** and **Copy**.
- **Run Query** shows the results under the block, with the connection, environment and how long it took: a choice of result when there are several, a table that sorts by any column, a hundred rows at a time (**Previous rows**, **Next rows**), **Copy as CSV** and **Export CSV**. When rows were left out, it says so: raise `@rows` to keep more.
- **Tables** lists the connection's tables, each opening to its columns and their types; click a column to copy its name. **Write with AI** asks what the query should find or change, and **Write the Query** drafts it, knowing the tables.
- **Safety**: a query only reads unless it changes data, and a read runs in a transaction that's rolled back, so it can't change anything. A query that changes data shows **Changes data** and asks first (**Run Change**); it can't be undone here. In a protected environment you type the environment's name to run it.
- **Trusted projects only**: queries run once the project is trusted, as its scripts do. Where it isn't yet, you're asked to trust it, and what you asked for goes ahead once you do. What ran, where and when is kept with the project on this computer.

<!-- /tabs -->
