# 0004. MCP as the protocol agents use to reach the OS

- **Status:** Accepted
- **Date:** 2026-11-27

## Context
The Model Context Protocol has become the common way for AI agents to discover and call tools. Claude Code, Codex and Gemini CLI speak it. Inventing our own agent protocol would cut us off from those tools and add no value. What MCP lacks is enforcement: tool annotations are self-declared hints, and servers run with the user's full rights.

## Decision
Expose the OS to agents through a system MCP server (`os-mcp`) that runs by default. Enforcement lives behind it in the broker. Specifically:
- Transport over a Unix socket via a stdio bridge command, never a TCP port.
- Caller identity from kernel facts, not from the client.
- Approvals on the compositor's trusted surface, never through MCP elicitation, which the client draws.

## Consequences
- Any MCP-capable agent works with the OS unmodified.
- Our manifest format should map cleanly to MCP tool definitions.
- We must track MCP spec changes.
