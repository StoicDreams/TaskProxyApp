<webui-tabs theme="info" transition-timing="200">
    <webui-button slot="tabs">Adding Projects</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Single Project**: Click **Select Project Folder** to target a local directory. Task Proxy keeps the project's pages, navigation and variable definitions in a `.taskproxy` folder there, made when first needed.
        - **Multiple Projects**: Click **Add Multiple Projects** to bulk-import several directories at once. 
        - **Existing Projects**: Selecting a folder that already contains a `.taskproxy` directory automatically loads its existing configuration.
        </webui-page-segment>
    </webui-content>
    
    <webui-button slot="tabs">Managing Projects</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Switching Projects**: Use the **Project** dropdown located in the left navigation drawer to switch your active workspace context.
        - **Renaming**: Click the pencil beside a project's name in Settings' **Projects** tab, type the new name and click **Rename**. This changes its name in Task Proxy only. 
        - **Removing**: On Settings' **Danger** tab, click **Remove Project** and confirm to take the project out of Task Proxy. This action is safe and will **not** delete your actual files or the `.taskproxy` folder.
        </webui-page-segment>
    </webui-content>
</webui-tabs>
