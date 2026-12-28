# ![Halcyon XR](data/branding/halcyon-xr-banner-dark-3x1.png)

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
 - Playspace mover
 - Dictation support
 - Audio device patchbay with auto switching

Note: This is an experimental vibe-code project.

## Build and run

You need GNOME 49–51 or KDE Plasma 6.8 or newer, [Monado](https://monado.freedesktop.org/) (for example through Envision) or SteamVR, and Rust 1.97 or newer.

1. Install what the build needs:

   | | |
   |---|---|
   | Arch | `base-devel cmake clang python gtk4 pipewire libxkbcommon shaderc vulkan-headers vulkan-icd-loader` |
   | Debian, Ubuntu | `build-essential cmake clang libclang-dev pkg-config python3 libgtk-4-dev libpipewire-0.3-dev libxkbcommon-dev libshaderc-dev glslc libvulkan-dev` |
   | Fedora | `gcc-c++ cmake clang-devel pkgconf-pkg-config python3 gtk4-devel pipewire-devel libxkbcommon-devel libshaderc-devel glslc vulkan-headers vulkan-loader-devel` |

   ```sh
   rustup target add wasm32-unknown-unknown
   ```

2. Build. Keep the folder afterwards, as Halcyon runs from it:

   ```sh
   tools/build-host.sh
   ```

3. Start the launcher:

   ```sh
   tools/start-launcher.sh
   ```

In the launcher, install the GNOME extension (then log out and back in) or the KDE bridge. Start Monado or SteamVR and press **Launch Halcyon**. The first time, your desktop asks you to approve it.

The launcher can also have Envision or SteamVR start Halcyon for you. It stays in the tray, and finishes file moves and video conversions even if VR stops.

[BUILDING.md](BUILDING.md) has the build options, optional programs, and how to do all this without the launcher.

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


## Uninstall

Quit Halcyon and its launcher, Envision and SteamVR, then run:

```sh
tools/uninstall.py
```

On GNOME, log out and back in to finish. Add `--purge` to also delete Halcyon's settings, speech models and logs, or `--dry-run` to only see what would be removed.

Afterwards you can delete this folder. Run the script first: the extension is a link into it. Don't use **Remove** in GNOME's Extensions app, because it deletes the extension's source files from this folder.
