# Scaffolds: making a gizmo

A scaffold is a folder with a `scaffold.toml` and a program. It adds gizmos to Halcyon's drawer, and items to the menu of files. Halcyon starts the program when it is first needed and talks to it in JSON lines over stdin and stdout.

## Where it goes

- **A gizmo for one user**: `$XDG_DATA_HOME/halcyon/scaffolds/<id>/` (default `~/.local/share/halcyon/scaffolds`). This is the right place unless the user wants it to be part of Halcyon.
- **One that comes with Halcyon**: `scaffolds/<id>/` in the repository.

The folder has the same name as the `id`. Ids are a-z, 0-9, `-` and `_`. Folders that begin with a dot are skipped.

Halcyon looks at both places every second. A new or changed scaffold is there after about two seconds, without a build or a restart. If it doesn't come, the host log says why (`[scaffolds] … is not used`).

## The user has to allow it

A scaffold isn't sandboxed: it has all the rights of the user. One of the user's own runs only after the user has pressed **Allow** on its gizmo, and that holds for exactly the files that are in the folder then. After any change they are asked again, so write the files in one go, and keep what the program makes out of its folder. A built-in one is asked about if it is new or changed since Halcyon started. An agent must never try to allow one itself, such as by writing `allowed-scaffolds.json`.

A scaffold with only menu items and no gizmo has nothing to ask with, so it only works as a built-in one. A folder may hold up to 2000 files and 64 MB, and no links that lead out of it.

## The short way: one Python function

Most gizmos only turn inputs into a result. For those, copy `crates/halcyon-scaffold/src/simple/main.py` unchanged into the folder and add three files.

`scaffold.toml`:

```toml
id = "word-counter"
name = "Word counter"
protocol = 1
run = ["python3", "-B", "main.py"]
needs = ["python3"]

[[gizmo]]
id = "gizmo"
label = "Word counter"
run = "Count"                 # the label of its button
output = true                 # it has a node for results
guide = "Counts the words of a text file."

[[gizmo.input]]
id = "text"
label = "Text"
type = "file"                 # text, file, folder or choice
extensions = ["txt", "md"]
```

`inputs.json`, the same inputs once more, for `main.py`. It can also say `"optional": true`, and a choice has its `choices` here:

```json
[{ "id": "text", "label": "Text", "type": "file", "extensions": ["txt", "md"] }]
```

`gizmo.py`:

```python
def run(inputs, out):
    words = sum(len(open(p, encoding="utf-8").read().split()) for p in inputs["text"])
    return f"{words} words"
```

- `inputs` is a dict by input id. A text or a choice is a `str`, a folder is its path, a file is a list of paths. An optional input that isn't set is `None`.
- `out` is an empty folder for results. Return a text, a path or a list of paths. Without a return value, all that is in `out` is the result.
- An exception fails the run, and its last line is shown to the user.
- Each run is a process of its own. It can be stopped, and `print` does no harm.

## The whole protocol

For progress, several gizmos, menu items or a server that stays up, write the program yourself. `image-convert/` is a small example with menu items only, `comfy-printer/` a large one with a gizmo. The fields of `scaffold.toml` are in `crates/halcyon-scaffold/src/manifest.rs`.

Each message is one JSON object on one line with a `type`. Ignore types you don't know. Write nothing else to stdout; stderr goes into the report of a crash.

Halcyon says:

| `type` | Fields | Meaning |
|---|---|---|
| `start` | `protocol`, `temp`, `data` | Answer `ready` within 10 seconds. `data` is the folder for what it keeps |
| `gizmo` | `object`, `gizmo`, `state` (`taken`, `gone`), `tag` | One was taken out or put away. `object` is its id from now on |
| `input` | `object`, `input`, `text` or `files` | An input was set; with neither it was cleared |
| `choose` | `object`, `option`, `choice` | Another choice |
| `run` | `job`, `object`, `temp` | The button. Results go into `temp` |
| `spoken` | `job`, `object`, `text`, `temp` | Something was said to it, with `speak = true` |
| `menu` | `job`, `item`, `choice`, `files` or `object`, `temp` | A menu item, of files or of the gizmo |
| `applies` | `ask`, `item`, `files` | Does this item fit? Answer within half a second |
| `action`, `answer` | `object`, `action`; `ask`, `values` | A button of `needs`, or the answer to a `question` |
| `cancel` | `job` | Stop it |
| `stop` | | End within 2 seconds |

The program says:

| `type` | Fields | Meaning |
|---|---|---|
| `ready` | | After `start` |
| `progress` | `job` and/or `object`, `fraction` (0 to 1 or null), `text`, `label` | How far it is |
| `result` | `job`, `files`, `text`, `caption` | Done. The files have to be in the job's `temp` |
| `error` | `job` and/or `object`, `text`, `detail`, `inputs` | It failed. `text` is for the user; `inputs` are those still to be set |
| `options` | `object`, `options` (`id`, `label`, `choices`, `chosen`) | Settings, or what a choice input offers if the id is that input's |
| `set` | `object`, `input`, `text` or `files` | Shows a value in an input |
| `needs` | `object`, `input`, `text`, `actions` | It can't work yet; without an input it is ready |
| `question`, `withdraw` | `ask`, `object`, `title`, `actions`; `ask` | Asks with buttons, or takes that back |
| `open` | `job`, `folder` or `url` | Shows it. Only for a menu item |

Every job ends with one of `result`, `error` or `open`.

## Good manners

Never change or delete the files that come in. Ask before anything is downloaded or installed. Use only Python's standard library, or name the programs that are needed in `needs`. Results are temporary: the user drags out what they want to keep.
