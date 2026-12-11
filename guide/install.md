# Install

You need a 64-bit computer and a graphics card with Vulkan, DirectX 12 or Metal. Most from the last
ten years have one. Graft does all its image work there, so a faster card makes large photos
smoother.

| | Download | State |
|---|---|---|
| **Windows** 10 or 11 | [Installer](https://github.com/golubevcg/graft/releases/latest/download/Graft-Windows-setup.exe) or [zip](https://github.com/golubevcg/graft/releases/latest/download/Graft-Windows.zip) | Made and used on Windows |
| **macOS** 11 or newer | [Disk image](https://github.com/golubevcg/graft/releases/latest/download/Graft-macOS.dmg), for Apple and Intel processors | Experimental |
| **Linux** (x86_64) | [AppImage](https://github.com/golubevcg/graft/releases/latest/download/Graft-Linux-x86_64.AppImage) | Experimental |

Experimental means it is new and nobody has used it for real yet. If you try one, please
[say how it went](https://github.com/golubevcg/graft/issues).

Older versions, and what changed, are on the
[releases page](https://github.com/golubevcg/graft/releases).

## Windows

Run the installer. It asks one question, about a desktop shortcut, and needs no administrator. A newer
installer replaces the version you have.

The zip is the same program without installing: unpack it anywhere and run `graft.exe`.

> **"Windows protected your PC"**
>
> Graft isn't signed with a paid certificate, so Windows may warn you the first time. Choose
> **More info**, then **Run anyway**.

## macOS

1. Open the disk image and drag **Graft** onto **Applications**.
2. Open Graft. macOS says it can't check the app, because Graft isn't registered with Apple. Choose
   **Done**.
3. Go to **System Settings › Privacy & Security**, scroll down to the note about Graft and choose
   **Open Anyway**.

You only do this once for each version. Use <kbd>⌘</kbd> wherever this guide says <kbd>Ctrl</kbd>.

## Linux

1. Allow the file to run: right-click it, open its properties and tick the box for running it as a
   program. Or, in a terminal:

   ```
   chmod +x Graft-Linux-x86_64.AppImage
   ```
2. Open it.

It needs Ubuntu 22.04, Debian 12, Fedora 36 or anything newer, with a Vulkan driver. If it doesn't
start, install your system's Vulkan packages. On Ubuntu and Debian:

```
sudo apt install libvulkan1 mesa-vulkan-drivers
```

## Removing it

On Windows, uninstall Graft in **Settings › Apps**, or delete the folder if you used the zip. On macOS
and Linux, delete the app.

Your edits stay next to your photos. Your library and presets stay in
[Graft's app data](files.md#everything-else) until you delete them too.
