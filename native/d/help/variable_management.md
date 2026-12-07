## Variable Management Help

<webui-tabs theme="info" transition-timing="200">
    <webui-button slot="tabs">Variable Scopes</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        Variables in Task Proxy are prioritized by scope to allow local overrides of broader settings. When a variable is requested, Task Proxy checks in this order:
        1. **Page Scope**: Variables defined only for the currently active page. Highest priority.
        2. **Project Scope**: Variables defined for this project. Their names and defaults are saved in `.taskproxy`, and the values you enter stay encrypted on your computer.
        3. **Global Scope**: Variables saved in the app's secure local storage, persisting across all projects. Useful for personal secrets (like API keys or PATs).
        </webui-page-segment>
    </webui-content>
    
    <webui-button slot="tabs">Environments</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Switching**: Use the Environment dropdown in the Project tab to swap between different variable sets (e.g., `dev`, `prod`).
        - **Managing**: Click **Manage** to rename existing environments, delete them, or create new ones.
        - **Storage**: Each environment's values are encrypted and kept on your computer, so they are not committed. Variable names, types, and default values are saved to `.taskproxy/Variables.json`, which is committed with your project.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Sync</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Your computers**: Global and project variables can sync with your other computers running Task Proxy, approved for sync in Settings, under **Remote Connections**. Values go only directly between your computers while they're connected, never through Stoic Dreams' servers, and browsers never get them.
        - **Choosing what syncs**: Each variable's sync button (the arrows in its row) switches it on or off; it's off until you switch it on. **Sync every global variable** (or project variable) switches a whole scope on, and a variable switched off then is left out. Hover over the button to see whether it syncs, and when it last changed on another computer.
        - **Projects**: A project is matched on your computers by its git remote, not its folder. A project with no remote, or one whose remote differs, can be linked by hand to the same project on another computer. Each environment's values sync to the same environment there.
        - **Changes**: A change reaches your computers that are connected at once. One that was off catches up the next time it's connected to any of your computers that has the change. Clearing or deleting a variable syncs too.
        - **Both changed**: When a variable changed on two computers before they synced, both values are kept, and each computer uses its own until you choose one with its **Keep** button. The value you keep reaches the others.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Using Variables</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **In Scripts**: Task Proxy automatically injects your variable values into PowerShell scripts when executing them. Define them as standard PowerShell variables (e.g., `$MyVariable`).
        - **In Pages**: Use all-caps snake case wrapped in curly braces (e.g., `{MY_VARIABLE}`) to inject a variable directly into your custom page markdown.
        - **Variable Toggles**: Use the "Enabled" toggles at the top of the manager to quickly test scripts or pages without Page, Project, or Global variables interfering.
        </webui-page-segment>
    </webui-content>
</webui-tabs>
