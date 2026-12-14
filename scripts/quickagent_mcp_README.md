# QuickAgent Antigravity MCP Setup

This folder bundles everything needed for **Antigravity** (or any MCP client) to control
your locally running QuickAgent desktop app using zero third-party dependencies (Python 3
standard library only).

## Included Files

- `quickagent_mcp.py` — Cross-platform Stdio MCP server (auto-discovers QuickAgent via
  `runtime-port.json` in `%APPDATA%\com.grow.agent` on Windows,
  `~/.local/share/com.grow.agent` on Linux, or `~/Library/Application Support/com.grow.agent`
  on macOS).
- `SKILL.md` — Companion Antigravity skill explaining how to pick models, avoid concurrent
  edit conflicts, and handle tool approvals.

## Setup Instructions (for Antigravity or manual setup)

1. **Merge the `quickagent` MCP server into Antigravity's global `mcp_config.json`**:
   - Windows: `%USERPROFILE%\.gemini\config\mcp_config.json`
   - Linux / macOS: `~/.gemini/config/mcp_config.json`

   Example entry (replace the path with the actual absolute path of `quickagent_mcp.py` in
   this directory; use `"python"` on Windows or `"python3"` on Linux/macOS):

   ```json
   {
     "mcpServers": {
       "quickagent": {
         "command": "python",
         "args": [
           "<ABSOLUTE_PATH_TO>/mcp/quickagent_mcp.py"
         ]
       }
     }
   }
   ```

   *(If `mcp_config.json` already has other entries under `mcpServers`, preserve them and
   only add/update the `"quickagent"` key.)*

2. **Install the companion global Skill**:
   - Copy `SKILL.md` from this directory to:
     - Windows: `%USERPROFILE%\.gemini\config\skills\quickagent-control\SKILL.md`
     - Linux / macOS: `~/.gemini/config/skills/quickagent-control/SKILL.md`

3. **Activate**:
   - Make sure QuickAgent desktop is running, then open a new Antigravity conversation
     (or reload MCP servers) and call `qa_status` / `qa_list_models` to verify.
