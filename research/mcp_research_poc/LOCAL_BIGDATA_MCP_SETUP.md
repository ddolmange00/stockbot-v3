# Local Bigdata MCP setup

Registered project MCP server in root `.mcp.json`.

- Server: `bigdata`
- Remote endpoint: `https://mcp.bigdata.com`
- Authentication: `x-api-key` from environment variable `BIGDATA_API_KEY`
- Secret is NOT stored in `.mcp.json`.

## Required user-side credential
Create/obtain a Bigdata.com developer API key, then expose it to the MCP host process as `BIGDATA_API_KEY`.

Example PowerShell for the current shell only:
`$env:BIGDATA_API_KEY="<your key>"`

After the key exists, restart/reload the MCP-capable host and run a tools/list smoke test, followed by a single VLO query.

Do not commit API keys or put them directly in source-controlled config.