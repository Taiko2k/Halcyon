# Building and installing Halcyon

The [README](README.md) has the short version. This is the rest.

## Build options

`tools/build-host.sh` builds everything into `target/host` and says what to install if something is missing.

- **Speech:** it uses ROCm if that is installed (with hipBLAS and rocBLAS), else Vulkan. If ROCm is in an unusual place, set `ROCM_PATH`. Choose with `HALCYON_VOICE_BACKEND=hip`, `vulkan` or `cpu`. With `cpu` you need neither ROCm nor the Vulkan packages (`shaderc`/`glslc` and the headers), but dictation is slower.
- **Older processors:** Halcyon needs an x86-64 CPU with AVX2 (Intel since 2013, AMD since 2015). For an older one, build on it with `GGML_NATIVE=ON tools/build-host.sh`.
- **Without SteamVR:** `tools/build-host.sh --no-openvr`.
- **Rust from your distribution:** instead of `rustup target add`, install its WASM package (Arch: `rust-wasm`, Fedora: `rust-std-static-wasm32-unknown-unknown`).

Halcyon loads files from this folder. If you move it, build again and press **Repair** in the launcher's **Setup**.

It always builds into `target/host`, even if you have set `CARGO_TARGET_DIR` for other projects.

## If it doesn't start

The launcher shows the reason. The full log is `$XDG_RUNTIME_DIR/halcyon-host.log` (usually `/run/user/1000/halcyon-host.log`); it is deleted when you log out, so copy it first if you want to report a problem. It doesn't have what you type or dictate, but it can name your apps, folders and devices: look through it before you share it. The logs of Monado and of plugins, when the launcher started them, are in `$XDG_STATE_HOME/halcyon` (usually `~/.local/state/halcyon`). When you start `tools/halcyon-host-run.sh` in a terminal, the log is shown there, too.

## Optional programs

- `pactl`, `pw-dump` and `pw-link` (PulseAudio and PipeWire command line tools): audio devices and the patchbay
- `ffmpeg`: video, video conversion and some audio formats
- ImageMagick (`magick`) and Python 3: image conversion. JPEG XL also needs `cjxl` and `djxl`
- Ollama and a GPU with lots of VRAM: the local LLM

Speech models are offered for download in the headset the first time you use dictation.

## Agents

All agents are off at first. In Halcyon's settings, turn on **Local agents** or **Cloud agents** under **Experiments**, then choose the ones you want in the **Agents** tab that appears. Turning a kind off again turns off its agents, too.

- **Local** uses a model in Ollama on your computer.
- **Codex, Claude, Gemini and Qwen** use the command line program of that name and your account with it. What you say to them goes to that service, with the titles of the windows on the dashboard, what you point and look at, and your last few clicks. What you type or dictate elsewhere doesn't. They work in this folder and can change Halcyon's own files without asking. Other actions, such as most commands, show an Allow/Deny bubble first, but some are allowed in advance: Codex runs commands in its sandbox, and Claude may run `cargo`. Use `git diff` to see what they changed.

## The launcher

`tools/start-launcher.sh` shows the launcher's window. To start it from your app menu instead, turn on **Menu entry** in its **Setup**. There is only ever one: starting it again brings back its window. When Halcyon is started any other way, it starts the launcher in the tray only (`--no-launcher` prevents that).

GNOME shows tray icons only with an extension such as AppIndicator. Without a tray, the launcher shows its window instead.

**Launch VR** starts the runtime chosen in the menu, then Halcyon and, with Monado, the plugins that are on. **Stop** ends what the launcher has started. It leaves alone a Monado or SteamVR that something else started, but Halcyon can still be switched on for it, and with Monado plugins, too. If the launcher crashes, VR goes on and the next launcher takes it over; quitting it ends VR, after asking.

- **Plugins** are the programs Envision lists, too: a desktop file with `X-XR-Plugin=true`, and optionally `X-XR-Plugin-Exec` and `X-XR-Plugin-Execution-Time` (`after-start` or `after-stop`). Which ones are on is separate from Envision. openhouse is always listed, also when it isn't installed.
- **With SteamVR chosen**, the list shows the overlays SteamVR knows instead, and the switches set which of them start with SteamVR; they are the same as in SteamVR's own settings. SteamVR starts them, not the launcher, and plugins stay off. They can't be changed while SteamVR runs. Halcyon's switch is then the same as **SteamVR** in **Setup**, once that is installed; while VR runs, it only starts or ends Halcyon.
- **Settings** are passed to Monado as environment variables, whose names are shown. Only what you change is set, except `STEAMVR_LH_ENABLE`, which is on if SteamVR is installed: Monado then uses SteamVR's lighthouse driver for tracking. They apply when VR starts. The headset's display modes can be chosen after the first launch, as only Monado knows them.
- **OpenVR** chooses between [xrizer](https://github.com/Supreeeme/xrizer) and [OpenComposite](https://gitlab.com/znixian/OpenOVR), which run games made for SteamVR on Monado. They are looked for in `/opt`, `/usr/lib`, `/usr/share`, the same folders in `/usr/local`, and `$XDG_DATA_HOME`.
- **While Monado runs**, `openxr/1/active_runtime.json` and the runtime in `openvr/openvrpaths.vrpath` (both in `$XDG_CONFIG_HOME`) lead to it. Afterwards they are put back.

Steam runs many games in a container that doesn't see Monado. For these, press **Add** beside **Steam games** in the launcher, then log out and back in. It writes `environment.d/halcyon-steam.conf` in `$XDG_CONFIG_HOME`, and is only shown while nothing else sets the variable. To set it for a single game instead, use the launch options `PRESSURE_VESSEL_IMPORT_OPENXR_1_RUNTIMES=1 %command%`.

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

The bin buttons in the launcher's **Setup** remove one part each. **Menu entry** is both the launcher in the app menu and the Halcyon plugin in Envision: turning it off removes both. To remove everything, quit Halcyon and its launcher, Envision and SteamVR, then run:

```sh
tools/uninstall.py
```

On GNOME, log out and back in to finish. Options:

- `--dry-run` only shows what would be removed.
- `--purge` also deletes Halcyon's settings, speech models and logs, after asking.
- `--only gnome|kde|launcher|envision|steamvr|steam-games` removes just that part.

It removes:

- **GNOME:** the extension.
- **KDE Plasma:** the bridge's two files (its permission to use KWin, and how D-Bus starts it).
- **Launcher:** its entry in the app menu.
- **Envision:** the Halcyon plugin and its entry in the plugin list.
- **SteamVR:** the files Halcyon wrote for it, its entry in SteamVR's app list and its autostart setting. If you changed Halcyon's bindings in SteamVR, SteamVR keeps those itself.
- **Steam games:** the file that lets them find Monado. It takes effect at the next login.
- **Monado:** nothing to remove. If the playspace is still shifted, restart Monado.

Screenshots in `Pictures/Halcyon` and videos in `Videos/Halcyon` are kept. At the end it lists what is left in Halcyon's own folders.

Afterwards you can delete this folder, but run the script first: the extension is a link into it. Don't use **Remove** in GNOME's Extensions app, because it deletes the extension's source files from this folder.
