<webui-tabs theme="info" transition-timing="200">
    <webui-button slot="tabs">Parts</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Opening it**: Click **Parts** among the project's screens at the bottom of the navigation.
            - **A part** is anything you look into as one: an app, a form, a service. Choose one to see everything about it together.
            - **Errors**: Its errors in the last two weeks, counted by day, from the logs indexed on the Logs page, with the newest listed. **Open in Logs** shows its search on the Logs page's Search and Reports tab.
            - **Recent commits** that changed its code, from whichever repository holds it, nested ones included.
            - **Docs**, **Tickets** and **Scripts** are buttons: a docs page opens, a ticket search opens its plugin's page or the web address, and a script runs in Terminals.
            - **Code**: Its files and folders, each opened in Files.
        </webui-page-segment>
    </webui-content>
    <webui-button slot="tabs">Adding Parts</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Add Part**, or **Edit Part** for the one shown: its name, a group (Apps, Forms...) and a description.
            - **Code**: Files, folders or patterns such as `site/forms/contact*`, from the project's folder, a line each.
            - **Log search**: How its entries are found in the logs, such as `form=contact` or `app:shop` (see the Logs page's help).
            - **Docs**: Tick the project's pages about it.
            - **Tickets**: A line each as `Name | where`: an app route, such as a plugin page's search, or a web address.
            - **Scripts**: The project's `.ps1` files, a line each.
            - Parts are saved in the project's `.taskproxy/parts.json`, committed with it. A long list can be written by a script of the project's own, for example from its ORM definitions or a folder of forms: the file is plain JSON, `{ "parts": [ { "id", "name", "group", "description", "code": [], "logs", "docs": [], "tickets": [ { "name", "to" } ], "scripts": [] } ] }`.
        </webui-page-segment>
    </webui-content>
</webui-tabs>
