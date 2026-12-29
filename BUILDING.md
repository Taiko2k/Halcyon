# Building and installing Halcyon

The [README](README.md) has the short version. This is the rest.

## Build options

`tools/build-host.sh` builds everything into `target/host` and says what to install if something is missing.

- **Speech:** it uses ROCm if that is installed (with hipBLAS and rocBLAS), else Vulkan. If ROCm is in an unusual place, set `ROCM_PATH`. Choose with `HALCYON_VOICE_BACKEND=hip`, `vulkan` or `cpu`. With `cpu` you need neither ROCm nor the Vulkan packages (`shaderc`/`glslc` and the headers), but dictation is slower.
- **Older processors:** Halcyon needs an x86-64 CPU with AVX2 (Intel since 2013, AMD since 2015). For an older one, build on it with `GGML_NATIVE=ON tools/build-host.sh`.
- **Without SteamVR:** `tools/build-host.sh --no-openvr`.
- **Rust from your distribution:** instead of `rustup target add`, install its WASM package (Arch: `rust-wasm`, Fedora: `rust-std-static-wasm32-unknown-unknown`).

Halcyon loads files from this folder. If you move it, build again and press **Repair** in the launcher.

It always builds into `target/host`, even if you have set `CARGO_TARGET_DIR` for other projects.

## If it doesn't start

The launcher shows the reason. The full log is `$XDG_RUNTIME_DIR/halcyon-host.log` (usually `/run/user/1000/halcyon-host.log`); it is deleted when you log out, so copy it first if you want to report a problem. When you start `tools/halcyon-host-run.sh` in a terminal, the log is shown there, too.

## Optional programs

- `pactl`, `pw-dump` and `pw-link` (PulseAudio and PipeWire command line tools): audio devices and the patchbay
- `ffmpeg`: video, video conversion and some audio formats
- ImageMagick (`magick`) and Python 3: image conversion. JPEG XL also needs `cjxl` and `djxl`
- Ollama and a GPU with lots of VRAM: the local LLM

Speech models are offered for download in the headset the first time you use dictation.

## Agents

All agents are off at first. In Halcyon's settings, turn on **Local agents** or **Cloud agents** under **Experiments**, then choose the ones you want in the **Agents** tab that appears. Turning a kind off again turns off its agents, too.

- **Local** uses a model in Ollama on your computer.
- **Codex, Claude, Gemini and Qwen** use the command line program of that name and your account with it. What you say to them, and the names of the windows and controls you point at, go to that service. They work in this folder and can change Halcyon's own files without asking. Other actions, such as most commands, show an Allow/Deny bubble first, but some are allowed in advance: Codex runs commands in its sandbox, and Claude may run `cargo`. Use `git diff` to see what they changed.

## The launcher

`tools/start-launcher.sh` shows the launcher's window. To start it from your app menu instead, choose **Install desktop menu entry** in its menu. There is only ever one: starting it again brings back its window. When Halcyon is started any other way, it starts the launcher in the tray only (`--no-launcher` prevents that).

GNOME shows tray icons only with an extension such as AppIndicator. Without a tray, the launcher shows its window instead.

Moving and copying files and converting videos happens in the launcher, so this goes on if Halcyon stops. Videos that finish while Halcyon is gone are put in `Videos/Halcyon`.

## Without the launcher

| | |
|---|---|
| GNOME extension | `tools/install-extension.sh`, then log out and back in |
| KDE bridge | `tools/install-kde.sh` |
| Envision | `tools/install-envision-host-plugin.sh`, then enable "Halcyon" in Envision's plugin list |
| SteamVR | Quit SteamVR, then `tools/install-steamvr.py`. To start Halcyon with SteamVR, turn it on in SteamVR's settings under **Startup / Shutdown > Choose Startup Overlay Apps** |
| Launcher in the app menu | `tools/install-launcher.sh` |
| Start Halcyon | `tools/halcyon-host-run.sh`, with Monado or SteamVR running |

## Uninstalling

The launcher's bin buttons remove one part each, and its menu removes the desktop menu entry. To remove everything, quit Halcyon and its launcher, Envision and SteamVR, then run:

```sh
tools/uninstall.py
```

On GNOME, log out and back in to finish. Options:

- `--dry-run` only shows what would be removed.
- `--purge` also deletes Halcyon's settings, speech models and logs, after asking.
- `--only gnome|kde|launcher|envision|steamvr` removes just that part.

It removes:

- **GNOME:** the extension.
- **KDE Plasma:** the bridge's two files (its permission to use KWin, and how D-Bus starts it).
- **Launcher:** its entry in the app menu.
- **Envision:** the Halcyon plugin and its entry in the plugin list.
- **SteamVR:** the files Halcyon wrote for it, its entry in SteamVR's app list and its autostart setting. If you changed Halcyon's bindings in SteamVR, SteamVR keeps those itself.
- **Monado:** nothing to remove. If the playspace is still shifted, restart Monado.

Screenshots in `Pictures/Halcyon` and videos in `Videos/Halcyon` are kept. At the end it lists what is left in Halcyon's own folders.

Afterwards you can delete this folder, but run the script first: the extension is a link into it. Don't use **Remove** in GNOME's Extensions app, because it deletes the extension's source files from this folder.
