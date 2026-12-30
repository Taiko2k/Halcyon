# ![Halcyon XR](data/branding/halcyon-xr-slim.png)

Welcome to Halcyon, a VR dashboard and launcher for Linux.

Halcyon Dashboard acts as a shell and window manager to use your computer as a VR overlay. It works on Linux (GNOME or KDE Plasma only) with Monado or SteamVR. Window management is achieved via a bridge extension to your GNOME or KDE desktop.

![Halcyon’s dashboard in Aurora with Files open in dark mode showing sample folders and files](data/branding/halcyon-xr-files.webp)

## Features

 - View your apps in high resolution with proper UI scaling.
 - Launch desktop apps and Steam VR games.
 - Desktop apps go back to your desktop when you close VR.
 - Drag and drop files between windows and place them in 3D space.
 - Preview and manage files with the built in file manager.
 - Watch videos and other media in VR with the built in video player.
 - Read PDFs, EPUB, CBZ and txt files.
 - Organise files with the help of your local LLM.
 - Playspace move support.
 - Dictation support.
 - Audio device patchbay with auto switching.
 - Boost microphone feature. (Fix for the BSB)

ℹ️ Performance: This overlay is on the heavy side of RAM usage. CPU impact during game should be negligible. Performance not yet tested on Nvidia.

⚠️ Risk: This is experimental software coded using AI. Risk should be low but understand this software has undergone little testing. Enabling experimental AI features increases risk to moderate.

## Halcyon Launcher

<p align="center">
  <img src="data/branding/halcyon-launcher-stopped.png" width="48%" align="top" alt="The launcher before VR starts, with the Launch VR (Monado) button and switches for Halcyon Dashboard and openhouse">
  <img src="data/branding/halcyon-launcher-running.png" width="48%" align="top" alt="The launcher while VR runs, with a Stop button and the battery levels of the controllers and trackers">
</p>

Halcyon Launcher acts as a central location to launch, setup and configure your VR session.

Easily launch VR from its tray icon.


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

In the launcher, press **Install** under **Halcyon Dashboard**. That installs the GNOME extension (then log out and back in) or the KDE bridge. Choose Monado or SteamVR in the launcher's menu, then press **Launch VR**. If VR runs already, turn on **Halcyon Dashboard** in the list instead. The first time, your desktop asks you to approve it. If it doesn't start, see [the log](BUILDING.md#if-it-doesnt-start).


## Controls

Point at a window with either controller's laser.

| Action | Input |
|---|---|
| Show or hide the dashboard | System button (right thumbstick click on SteamVR) |
| Take a screenshot | Hold the system button |
| Click | Trigger or `A` |
| Right-click | `B` on a window |
| Dismiss an object | `B` on the object |
| Drag a window or object | Grip (for windows with a bar, this can be turned off in the settings) |
| Move the whole dashboard | Trigger on the long bar |
| Pull the docked window out and drag it | Trigger on the short bar beside the long bar |
| Move the playspace (Monado only) | Tap, then press and hold left `B`, pointing away from windows |
| Dictate to the target | Hold right `B` |
| Talk to the chosen agent | Tap, then press and hold right `B` (dashboard open) |
| Choose an agent | Double-tap right `B` on its orb |

On Touch controllers, the left `A` and `B` are `X` and `Y`.

### File 3D drag tutorial

 - Open the file manager from the main system tab
 - Hover over a file and pull trigger and move the pointer to initiate drag
 - Pull thumb stick ⬇ to pull file to your hand
 - Release to free object in 3D space (it is a reference to a file location)
 - Grab object again using grip
 - Push thumb stick ⬆ to move the file to another surface
 - **OR** drag copy node to target location to copy

## Uninstall

1. In the launcher's menu, open **Setup**. Press the bin button beside each part you installed, and turn off **Menu entry**.
2. Quit the launcher from its menu, and SteamVR and Envision if they run.
3. In Halcyon's folder, run this to remove what is left. It asks before it deletes your settings, speech models and logs:

   ```sh
   tools/uninstall.py --purge
   ```

4. Delete Halcyon's folder. On GNOME, log out and back in.

Your screenshots and videos are kept. Don't remove the extension in GNOME's Extensions app: that deletes files from Halcyon's folder. [More about uninstalling](BUILDING.md#uninstalling)

## Licence

Halcyon is free software under the [GNU GPL, version 3 or later](LICENSE). The bundled fonts and OpenVR bindings have their own licences, which are beside them.
