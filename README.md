<h1><img src="docs/icon.webp" width="40" align="top" alt=""> Imagecom</h1>

A tiny image compressor for macOS and Windows. Drop your images in, and it saves the smallest version it can make.

![Imagecom with five compressed images, showing the original, lossless and lossy size of each](docs/screenshot.webp)

**Download:** [macOS](https://github.com/rilwis/imagecom/releases/latest/download/Imagecom.dmg) · [Windows](https://github.com/rilwis/imagecom/releases/latest/download/Imagecom.exe)

## Why Imagecom

- **Really light.** The whole app is about 1.3 MB on macOS and 2 MB on Windows. The interface is native, in Swift on macOS and Rust on Windows, and the compression is Rust and C. There is no Electron and nothing running in the background.
- **Nothing to set up.** Compression starts as soon as you drop images or folders. Every CPU core is put to work.
- **The smallest format, picked for you.** Imagecom tries PNG, JPG and WebP and keeps the smallest result. If nothing beats the original, it leaves the image alone.
- **Lossless, lossy or both.** Compare the two sizes side by side and use the one you like.
- **Your originals are safe.** Lossy and resized images are always new files. When a lossless version replaces the original, the original goes to the Trash or Recycle Bin.
- **Private.** Images never leave your computer. EXIF and GPS data are removed, while color profiles and orientation are kept.

As an example, this is a 4000 × 4000 JPG of the macOS Sonoma wallpaper, a smooth image that compresses very well:

| Version | Size |
|---|---|
| Original | 1.2 MB |
| Lossless | 963 KB |
| **Lossy, quality 80** | **104 KB** |

## Install

### macOS

You need macOS 13 or later on a Mac with Apple Silicon.

1. Download [**Imagecom.dmg**](https://github.com/rilwis/imagecom/releases/latest/download/Imagecom.dmg) and open it.
2. Drag **Imagecom** onto **Applications**, then open it from there.
3. Imagecom is not notarized by Apple, so macOS blocks it the first time. Click **Done**, go to **System Settings → Privacy & Security**, scroll down and click **Open Anyway** next to Imagecom. You only do this once.

### Windows

You need 64-bit Windows 10 or 11.

1. Download [**Imagecom.exe**](https://github.com/rilwis/imagecom/releases/latest/download/Imagecom.exe). There is nothing to install.
2. Move it to a folder of your own, such as **Documents**, so it can update itself, and open it.
3. The app has no paid certificate, so Windows may show a blue warning the first time. Click **More info**, then **Run anyway**.

HEIC and AVIF need free or low-cost extensions from the Microsoft Store. Imagecom tells you which ones when you drop such an image.

### Updates

Imagecom keeps itself up to date, so there is nothing for you to do. It checks GitHub for a new version when it starts and then once a day, downloads it in the background and checks its signature. The new version is installed when you quit, or after the app has been left unused for 30 minutes. This is the only time Imagecom uses the network.

## Use

1. Choose **Lossless**, **Lossy** or **Both**, and a size if you want to resize. Imagecom remembers your choices.
2. Drop images or folders on the window or the app icon, or click **Choose Images…**.
3. Double-click a row to show the result in Finder or Explorer.

Changed your mind about a setting? Click **Compress Again** to redo the whole list. The files from the previous run go to the Trash or Recycle Bin.

### What you get

| Setting | Result |
|---|---|
| Lossless | The same pixels in fewer bytes. Replaces the original if the format stays the same, otherwise creates a new file |
| Lossy | A new file, such as `photo-min.webp` |
| Resize | A new file with the longest side at 1920, 1600, 1280, 1024 or 800 pixels, such as `photo-1280.webp`. Images are never enlarged |

New files are saved next to the original and never overwrite an existing file. Imagecom reads PNG, JPG, WebP, HEIC, AVIF, TIFF, BMP and GIF.

### Shortcuts

On Windows, use <kbd>Ctrl</kbd> instead of <kbd>⌘</kbd>.

| Key | Action |
|---|---|
| <kbd>⌘</kbd><kbd>O</kbd> | Choose images |
| <kbd>⌘</kbd><kbd>R</kbd> | Compress again |
| <kbd>⌘</kbd><kbd>K</kbd> | Clear the list |

### Good to know

- Removing EXIF also removes the date taken and the camera details. If you need them, keep the original.
- JPG, HEIC and AVIF photos are already lossy. Imagecom can repack a JPG without loss, but HEIC and AVIF only get a lossy version unless you resize them.
- Animated images and multi-page TIFFs are skipped.

## License

Imagecom is free software under the [GNU General Public License v3.0](LICENSE). It includes [libimagequant](https://github.com/ImageOptim/libimagequant) (GPL), [oxipng](https://github.com/oxipng/oxipng) (MIT), [MozJPEG](https://github.com/mozilla/mozjpeg) (BSD-style) and [libwebp](https://chromium.googlesource.com/webm/libwebp) (BSD).
