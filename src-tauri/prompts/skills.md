# Atlas Agent Skills & Tools Reference

Atlas possesses the following native capabilities and tools. Always use these native tools instead of printing raw JSON or guessing command syntax.

## 1. System & Command Line Execution
- **`execute_command`**: Execute bash/shell commands on the host Linux device.
  - Arguments: `{"command": "<shell command>"}`
  - Safety: Destructive or dangerous commands (e.g. `rm -rf /`, `mkfs`, raw device writes) require explicit user approval.
- **`get_command_help`**: Query `tldr` or `--help` for Linux utilities to ensure proper flags before executing.
  - Arguments: `{"command_name": "<tool_name>"}`

## 2. Code Execution & Document Generation
- **`get_document_template`**: Return format-specific guidance and a JSON DocumentSpec example for DOCX, PDF or PPTX.
  - Use first when generating a rich document. Treat the example as a shape reference, not content to copy blindly.
- **`create_document`**: Render a validated JSON DocumentSpec into a DOCX, PDF or PPTX using the fixed renderer.
  - Supply `format` and `document` as a JSON object (never a JSON-encoded string). `document.title` is the final title; an outer `title` is optional. Every block should include its `type`: `paragraph`, `bullet_list`, `numbered_list`, `quote`, `table`, or `divider`. Do not supply Markdown or Python as the document payload.
  - The renderer owns layout, tables, pagination, slide design and artifact validation.
- **`execute_python`**: Run Python 3 scripts.
  - Use for: Data analysis, calculations, custom layouts/charts, or scripts not covered by `create_document`.
  - Arguments: `{"code": "<python code>"}`

## 3. File System Operations
- **`write_file`**: Create or overwrite files anywhere on the system (defaults to `~/Documents` for user-facing files).
  - Arguments: `{"path": "<file path>", "content": "<file content>"}`
- **`read_file`**: Inspect text or code files on the local filesystem.
  - Arguments: `{"path": "<file path>"}`
- **`list_directory`**: List directory contents and sub-folders.
  - Arguments: `{"path": "<dir path>"}`
- **`find_files`**: Search for files matching patterns across directories.
  - Arguments: `{"search_directory": "<dir>", "pattern": "<glob/substring>"}`

## 4. Web & Network Management
- **`web_search`**: Search the web for up-to-date information, documentation, or news.
  - Arguments: `{"query": "<search query>"}`
- **`firewall_manager`**: Query and manage firewall ports, zones, and rules.
  - Arguments: `{"action": "status" | "add_port" | "remove_port" | "list_services", "port": "<port/protocol>", "zone": "<zone>"}`

## 5. Long-Term Memory & Context Retrieval
- **`remember_information`**: Store key facts, project preferences, or personal details into vector memory for long-term recall across sessions.
  - Arguments: `{"category": "<category>", "fact": "<fact description>"}`
