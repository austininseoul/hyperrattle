---
name: hyperrattle-mcp
description: Connect to and use the HyperRattle MCP server and its live Web Studio. Load this to configure an MCP client, to select between the `hf_*` and engine tools, to edit a composition while a person watches in the studio, or to diagnose an MCP error.
---

# HyperRattle MCP and live studio

The MCP server gives you the same functions as the CLI, but it keeps the project open. Use MCP for many small edits. Use the CLI for one task. Read the `hyperrattle` skill for the HTML rules.

## Configure the client

`hyperframes init` writes `.mcp.json` into the project. Use `--no-mcp` to prevent this. To write the file yourself, use this content:

```json
{
  "mcpServers": {
    "hyperrattle": {
      "command": "hyperframes",
      "args": ["mcp", "--project", "."]
    }
  }
}
```

- Use an absolute path for `command` if the binary is not on `PATH`.
- Use an absolute path for `--project` if the client does not start the server in the project directory.
- The server can read and write only in the working directory. Add `--read-root <dir>` or `--write-root <dir>` for each other directory. An option replaces the default, so also list the project directory.

For a client that uses TOML, such as Codex:

```toml
[mcp_servers.hyperrattle]
command = "hyperframes"
args = ["mcp", "--project", "/absolute/path/to/my-video"]
```

## Select a tool

Use the `hf_*` tools for a composition. Use the engine tools only when no `hf_*` tool does the task.

| Task | Tool | Arguments |
| --- | --- | --- |
| Open a project | `hf_open_html` | `path` or `html`, not both |
| Read the document | `hf_get_html` | none |
| See clips and tracks | `hf_timeline` | none |
| Edit | `hf_patch_html` | `ops` |
| Insert a block | `hf_add_block` | `block`, `start`, `duration`, `track`, `text` |
| Find errors | `hf_lint` | none |
| See frames | `hf_snapshot` | `time`, `times` or `count`; `scale`, `max_side`, `output_path` |
| Export | `hf_render_video` | `output_path`, `format`, `start`, `end`, `fps`, `scale`, `quality` |
| Go back or forward | `hf_undo`, `hf_redo` | none |
| Find an effect | `list_effects` | `query`, `category`, `limit` |
| Find an engine command | `command_list` | `filter`, `menu`, `limit` |
| Run an engine command | `command_run` | `command`, `params` |
| See the permitted directories | `agent_folders` | none |

Resources: `hyperrattle://composition`, `hyperrattle://html`, `hyperrattle://effects` and `hyperrattle://commands`.

## Work loop

1. Call `hf_open_html` if the server started without `--project`.
2. Call `hf_timeline`. Use the element ids that it returns.
3. Call `hf_patch_html` with all the operations of one change.
4. Call `hf_lint`. Correct each error.
5. Call `hf_snapshot` with `{"count": 9}`. Look at the image.
6. If the result is worse, call `hf_undo` one time.
7. Call `hf_render_video` when the frames are correct. Read `warnings` in the result.

You can cancel `hf_render_video` with `notifications/cancelled` and the id of the request. The render stops before its next frame.

## Put one change in one call

One `hf_patch_html` call makes one undo step. All its operations succeed, or none of them do. Put operations that belong together in one call:

```json
{
  "ops": [
    {"op": "set_text", "element_id": "title", "text": "Ship faster"},
    {"op": "set_timing", "element_id": "title", "start": 0.4, "duration": 3.6},
    {"op": "set_style", "element_id": "title", "property": "color", "value": "#ffffff"},
    {"op": "add_effect", "element_id": "title", "effect": {"effect_id": "ec.stylize.glow", "params": {"glow_threshold": 55, "glow_radius": 40, "glow_intensity": 2}}}
  ]
}
```

| `op` | Fields (`?` = optional) |
| --- | --- |
| `set_timing` | `element_id`, `start?`, `duration?`, `track_index?` |
| `set_transform` | `element_id`, `x?`, `y?`, `width?`, `height?`, `rotation?`, `scale_x?`, `scale_y?`, `opacity?` |
| `set_text` | `element_id`, `text` |
| `set_style` | `element_id`, `property`, `value` (a string) |
| `add_effect` | `element_id`, `effect` (`effect_id`, `params`) |
| `update_effect_param` | `element_id`, `effect_index` (from 0), `param`, `value` |
| `remove_effect` | `element_id`, `effect_index` |
| `set_blend_mode` | `element_id`, `blend_mode` |
| `add_keyframe` | `element_id`, `keyframe` (`property`, `time`, `value`, `easing?`) |
| `remove_keyframe` | `element_id`, `property`, `time` |
| `set_expression` | `element_id`, `property`, `expression` (`null` removes it) |
| `add_element` | `html_snippet` |
| `delete_element` | `element_id` |
| `set_variable` | `name`, `value` |
| `set_composition_meta` | `width?`, `height?`, `fps?`, `duration?` |

The CLI command `hyperframes patch` accepts the same operations. An effect index changes after `remove_effect`. Remove the highest index first.

Write only the fields in this table. An unknown field gives the error `invalid-patch`, and none of the operations run.

## Live studio

A person can watch your edits in a browser.

1. Start the studio in the background: `hyperframes preview my-video --json`.
2. Read the first line of its output. It contains `url`, `ws` and `studio`. If `studio` is `null`, the server found no Web Studio bundle. Then the API operates, but there is no page to show.
3. Give `url` to the person.
4. Start the MCP server with the `ws` value:

```json
{
  "mcpServers": {
    "hyperrattle": {
      "command": "hyperframes",
      "args": ["mcp", "--project", ".", "--studio-ws", "ws://127.0.0.1:4310/ws"]
    }
  }
}
```

The studio and the MCP server must use the same project file. After an MCP edit, the studio reads the file again and shows the change. The studio also shows a direct edit of `index.html`.

The person can edit at the same time. Call `hf_get_html` or `hf_timeline` before you change something that you read earlier.

If a replacement of the full HTML goes over a file that the server cannot read or compile, the server first saves the old file next to it. `warnings` gives the name of this backup. Tell the person the name. Do not delete the backup.

Use port `0` to get a free port. Keep the default host. The studio has no login, so do not expose it to a network.

## Errors

| You receive | Meaning | Action |
| --- | --- | --- |
| JSON-RPC error `-32602` | An argument is unknown, missing or has the wrong type. The tool did not run. | Correct the arguments. Compare them with the tool schema. |
| JSON-RPC error `-32601` | The method does not exist. | Use `tools/list`. |
| JSON-RPC error `-32700` | The message is not valid JSON. | Send one JSON object on each line. |
| A result with `isError: true` | The arguments were correct, but the operation failed. | Read `error.code` and `error.hint` in the text. |

The text of an `isError` result has this form:

```json
{"ok":false,"error":{"code":"bridge-unavailable","message":"This build's hyperframes-bridge does not edit HTML","hint":"Rebuild with the full hyperframes-bridge; `hyperframes doctor` reports its status"}}
```

- `bridge-unavailable`: this build has a stub bridge. It cannot patch HTML, and its frames are empty. `hf_lint` gives the same code as a warning, and then it cannot find errors. Do not try again. Tell the person, and follow "A build with a stub bridge" in the `hyperrattle` skill.
- `invalid-patch`: an operation has an unknown field or an incorrect value. Correct it, and send all the operations again.
- `cancelled`: a request to cancel stopped the render.
- `nothing-to-undo`: the history is empty.
- A path outside the permitted directories fails. Call `agent_folders`. Then write to a permitted directory.
- After `command_run`, call `hf_get_html`. Make sure that the document contains the change. An engine command can change the project but not the HTML.

## Limits

Exports have no sound at present. `run_script` is refused when the server is confined to directories.
