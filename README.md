# ![Halcyon XR](data/branding/halcyon-xr-slim.png)

Welcome to Halcyon, a VR dashboard overlay.

Halcyon acts as a shell and window manager to use your computer in VR. It works on Linux (GNOME or KDE Plasma) with Monado (OpenXR) or SteamVR (OpenVR).

Window management is achieved via a bridge extension to your GNOME or KDE desktop.

![Halcyon’s dashboard in Aurora with Files open in dark mode showing sample folders and files](data/branding/halcyon-xr-files.webp)

## Features

 - View your apps in high resolution with proper UI scaling
 - Launch apps and move windows in your VR environment. They go back to your desktop when you close VR.
 - Drag and drop files between windows and place them in 3D space.
 - Preview and manage files and folders with the built in file manager.
 - Organise files with the help of your local LLM
 - Optional voice agents (Codex, Claude, Gemini or Qwen) that can change Halcyon itself while you use it. They are off until you turn them on under **Experiments** in the settings; [what they may do](BUILDING.md#agents)
 - Playspace mover
 - Dictation support
 - Audio device patchbay with auto switching

Performance: This overlay is on the heavy side of RAM usage. CPU impact during game should be negligible.

## Build and run

You need GNOME 49–51 or KDE Plasma 6.8 or newer, [Monado](https://monado.freedesktop.org/) (for example through Envision) or SteamVR, and Rust 1.97 or newer.

1. Install what the build needs:

   | | |
   |---|---|
   | Arch | `base-devel cmake clang python gtk4 pipewire libxkbcommon shaderc vulkan-headers vulkan-icd-loader` |
   | Debian, Ubuntu | `build-essential cmake clang libclang-dev pkg-config python3 libgtk-4-dev libpipewire-0.3-dev libxkbcommon-dev libshaderc-dev glslc libvulkan-dev` |
   | Fedora | `gcc-c++ cmake clang-devel pkgconf-pkg-config python3 gtk4-devel pipewire-devel libxkbcommon-devel libshaderc-devel glslc vulkan-headers vulkan-loader-devel` |

   For Monado you also need the OpenXR loader: `openxr` (Arch), `libopenxr-loader1` (Debian, Ubuntu) or `openxr-libs` (Fedora).

   ```sh
   rustup target add wasm32-unknown-unknown
   ```

2. Build. Keep the folder afterwards, as Halcyon runs from it. On KDE its path can't have spaces or special characters:

   ```sh
   tools/build-host.sh
   ```

3. Start the launcher:

   ```sh
   tools/start-launcher.sh
   ```

In the launcher's menu, open **Setup** and install the GNOME extension (then log out and back in) or the KDE bridge. Choose Monado or SteamVR in the same menu, then press **Launch VR**. If VR runs already, turn on **Halcyon Dashboard** in the list instead. The first time, your desktop asks you to approve it. If it doesn't start, see [the log](BUILDING.md#if-it-doesnt-start).

<p align="center">
  <img src="data/branding/halcyon-launcher-stopped.png" width="48%" align="top" alt="The launcher before VR starts, with the Launch VR (Monado) button and switches for Halcyon Dashboard and openhouse">
  <img src="data/branding/halcyon-launcher-running.png" width="48%" align="top" alt="The launcher while VR runs, with a Stop button and the battery levels of the controllers and trackers">
</p>

## Controls

Point at a window with either controller's laser.

| Input | Action |
|---|---|
| System button (right thumbstick on SteamVR) | Show or hide the dashboard |
| `B` on object | Dismiss object |
| Tap and hold left `B` | Move the playspace (Monado only) |
| Hold right `B` | Dictate to target |
| Grip | Drag target (for windows with a bar, this can be turned off in the settings) |
| Trigger on the long bar | Move the whole dashboard |
| Trigger on the short bar beside it | Pull the docked window out and drag it |
| Tap and hold right `B` | Dictate to the chosen agent |
| Double-tap right `B` on an orb | Choose that agent |


### File 3D drag tutorial

 - Open the file manager from the main system tab
 - Hover over a file and pull trigger and move the pointer to initiate drag
 - Pull thumb stick ⬇ to pull file to your hand
 - Release to free object in 3D space (it is a reference to a file location)
 - Grab object again using grip
 - Push thumb stick ⬆ to move file another surface
 - **OR** drag copy node to target location to copy
