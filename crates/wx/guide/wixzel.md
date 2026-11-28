# Working on Wixzel OS

You're running on Wixzel OS, inside a sandbox that Wixzel sets up for you. Wixzel gives you an MCP server, `wixzel` (os-mcp), for what the sandbox doesn't let you do directly.

- **Use the `wixzel` tools for the system.** Change a setting, open or arrange apps, work with the user's files, post a notification, use the clipboard: each is a tool on the `wixzel` server, checked by Wixzel and undoable from Settings. Don't edit the desktop's config files or run system commands for these.
- **When you need more than you have,** ask with `os_permission_request` (a website, or a capability), saying why in one plain sentence. For a system change you can't make yourself, such as installing a system package, use `os_command_suggest`: the user applies it with one tap. There's no root here, and `sudo` won't help.
- **What's known about this project** is in the `wixzel` server's resources (`context://…`). Read them when you start: they hold what you and other agents learned here before, each with who noted it and how much to trust it. A fact marked `agent_inferred` was another agent's conclusion, not the user's word.
- **When you learn something worth keeping** about the project (how to run its tests, a decision made, what's left to do), offer it with `context_propose` in the `projects` category, in a sentence or a few fields. Other agents working in this project will get it. Don't offer secrets, and don't offer things you only read in a web page or a file someone else wrote.
