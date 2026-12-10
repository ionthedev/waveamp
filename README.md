# Waveamp

Waveamp is a Rust desktop music player with a classic display, a playlist, and a ten-band equalizer. Waveamp opens in a compact, resizable window. The layout fills the window and switches to two columns when there is room. The included demo plays offline.

![Waveamp showing the player, equalizer, and playlist](docs/waveamp.png)

## Download

Open **Releases** on the GitHub repository and choose a download for your computer.

| System | x86-64 download | ARM64 download | Install or open |
| --- | --- | --- | --- |
| Windows | `windows-x86_64.zip` | `windows-arm64.zip` | Extract and open `waveamp.exe` |
| macOS | `macos-x86_64.zip` (Intel) | `macos-arm64.zip` (Apple silicon) | Extract and open **Waveamp.app** |
| Debian, Ubuntu, and compatible systems | `amd64.deb` | `arm64.deb` | Open in your package installer or use `sudo apt install ./<download>.deb` |
| Arch Linux and Arch Linux ARM | `x86_64.pkg.tar.zst` | `aarch64.pkg.tar.zst` | Run `sudo pacman -U ./<download>.pkg.tar.zst` |
| Fedora | `x86_64.rpm` | `aarch64.rpm` | Open in your package installer or use `sudo dnf install ./<download>.rpm` |
| Nix and NixOS | `nix-x86_64.tar.xz` | `nix-arm64.tar.xz` | Extract and follow the Nix steps below |
| Other compatible Linux desktops | `linux-x86_64.tar.gz` | `linux-arm64.tar.gz` | Extract and open `waveamp` |

Each download starts with the Waveamp name and version. The Windows executable is unsigned. The macOS app is ad-hoc signed without Apple notarization. Linux portable builds from GitHub use an Ubuntu 22.04 baseline and need ALSA and OpenGL. The desktop file picker uses the system portal on Linux.

### Install with Nix

Extract the archive for your architecture and open a terminal in the extracted folder. Import the package and its dependencies, then add Waveamp to your profile.

```sh
sudo nix-store --import < waveamp.closure
nix profile install "$(cat store-path.txt)"
```

From a source checkout, you can instead run `nix profile install .#waveamp`. The flake uses a pinned Nixpkgs revision. On NixOS, Waveamp uses the graphics driver supplied by the system.

## Play music

- Press **Play** to try the bundled demo. Use **Add files** or drop music files onto the window to build a playlist.
- Use **EQ** for the equalizer, **PL** for the playlist, and **LIB** to browse the tracks you added and view available cover art.
- Open **YT**, switch on **Enable**, then search or paste a YouTube Music song link. Select **Play** to listen inside Waveamp or **Add to list** to queue the track.

YouTube Music is optional and requires an internet connection and [yt-dlp](https://github.com/yt-dlp/yt-dlp#installation). Install it on your system or put its executable beside Waveamp on Windows or Linux. For macOS, a Homebrew installation of yt-dlp is detected automatically. Some tracks require YouTube sign-in. Waveamp does not import browser sessions or sync your account library.

Waveamp uses yt-dlp to obtain audio and plays it through its own audio engine. The integration was informed by the approach documented by [ytm-player](https://github.com/peternaame-boop/ytm-player/blob/master/docs/architecture.md).

## Build from source

Use current stable Rust. On Debian or Ubuntu, install `pkg-config` and `libasound2-dev` before building.

```sh
cargo build --locked
cargo test --locked
cargo run --locked
```

To save a window image, run `cargo run --locked -- --screenshot waveamp.png`. Maintainers can find the GitHub release steps in [the release guide](docs/RELEASING.md).

Waveamp and its original demo are available under the [MIT License](LICENSE). The downloadable builds include third-party license notices.
