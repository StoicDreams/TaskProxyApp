<webui-data data-page-title="Task Proxy Privacy Policy" data-page-subtitle="What Task Proxy keeps, what it sends, and to whom"></webui-data>

<webui-quote theme="primary">

Last updated December 6, 2026. This notice covers the Task Proxy app, made by Stoic Dreams LLC. Task Proxy works on your own computer: your projects, pages, scripts, and secrets stay there, and nothing is sent anywhere unless a feature you use needs it, as described below. The website www.taskproxy.com and Stoic Dreams' other sites are covered by their own privacy notice.

</webui-quote>

## What Stays on Your Computer

<webui-page-segment>

- **Your projects:** Task Proxy reads and changes the files of the projects you add, only on your computer. Their pages, navigation, and variable definitions are saved in each project's `.taskproxy` folder, where they are shared only the way the rest of the project is, such as through your Git server.
- **Your settings and values:** the list of your projects, your settings, and your variables' values, secrets included, are saved in Task Proxy's own data folder, encrypted (AES-256-GCM) with a security key kept in your operating system's credential manager. They are never saved in a project's folder.
- **What scripts print:** the output of the scripts you run, and the processes the Task Manager lists, are kept in memory while Task Proxy runs.
- **Websites in pages:** a website a page shows keeps its own sign-ins and data in a folder of Task Proxy's own, apart from Task Proxy and from other projects.

Task Proxy has no analytics, advertising, or tracking, and it doesn't report how you use it.

</webui-page-segment>

## What Is Sent, and Only When You Use It

<webui-page-segment>

- **Your Git servers:** the Git Controller fetches, pulls, and pushes with the remotes your repositories name, sending your access token only to the server it is for. It also asks GitHub or GitLab for the CI status of your branches.
- **AI providers:** Write with AI sends what you are working on (the changes for a commit or review, the page, file, or script you are writing, or the files you import) to the AI provider you set up, and nothing until you ask. What that provider does with it is up to its own terms. Your variables' values are never sent, but a provider that can read the project's files, such as Claude Code with Look at the project on, can read any file in it. API keys you give Task Proxy are kept encrypted on your computer and sent only to their provider.
- **Plugins:** a plugin you install can reach only the services it lists, such as Jira for the Jira plugin, with the settings you give it for a project.
- **Your Stoic Dreams account:** signing in is optional. When you sign in, Task Proxy keeps the session in your operating system's credential manager and learns only your account's id and name, never your email address.
- **Feedback:** a message you send with Feedback goes to Stoic Dreams, with your account when you're signed in.
- **Remote Connections:** when you turn it on, your computer is listed under your Stoic Dreams account, and our service (api.myfi.ws) passes the first signed messages between it and a browser, or another of your computers, that you approve. Everything after that goes directly between the two, encrypted. The list of browsers and computers you approved, the keys of the computers you connected to, and the log of what they did are kept only on your computer.
- **Updates and downloads:** Task Proxy loads icons and parts of its screens from cdn.myfi.ws, and checks there for new versions of itself, its plugins, and its language packs when you ask, or every six hours with automatic checks on. These requests say what is asked for, and, as with any request, the server sees your computer's network address. They carry nothing about you or your projects.
- **Websites you open:** a website a page shows, or a link you follow, is visited as a browser would visit it.

</webui-page-segment>

## Your Choices

<webui-page-segment>

- Every feature that sends something, other than loading icons and parts of its screens, is one you choose to use or turn on, and you can stop using it at any time.
- Removing a project from Task Proxy leaves its files as they are. Deleting your security key removes it from your credential manager only; your encrypted data stays as it is until the same key is entered again.
- To see, correct, or delete what Stoic Dreams holds about your account, or your feedback, email [support@stoicdreams.com](mailto:support@stoicdreams.com) from your account's address. We answer within 30 days.

</webui-page-segment>

## Children

<webui-page-segment>

Task Proxy is a tool for developers and isn't directed to children under 13. If you believe a child under 13 has given us personal information, email [support@stoicdreams.com](mailto:support@stoicdreams.com) and we will delete it.

</webui-page-segment>

## Changes to This Notice

<webui-page-segment>

When this notice changes, the new version comes with the next version of Task Proxy, with the date at the top changed.

</webui-page-segment>
