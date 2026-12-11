# Releasing Waveamp

## First upload

Extract the source bundle and use the extracted Waveamp folder as the root of a GitHub repository. Its top level contains the README, the Cargo manifest, and the hidden `.github` folder that contains the build workflow. GitHub Desktop on Windows and macOS can create and publish a repository from this folder.

## Check a build

1. In the GitHub repository, open **Actions → Build and package → Run workflow**.
2. Wait for the portable builds, Linux installer packages, and Nix jobs. The run offers six portable archives and eight Linux installer packages, with ARM64 and x86-64 downloads for every format.
3. Open the downloads on the corresponding computers and try the demo. Check file importing, resizing, and the equalizer. For YouTube Music, install yt-dlp and try both a song search and a pasted song link.

The workflow tests the Rust code on all six desktop targets, checks screenshots on both Linux architectures, and installs the Debian and Fedora packages in clean containers. It also checks the Arch package metadata and runs the Nix binaries before exporting their dependencies. These packages are attached to the GitHub release for direct download. Opening the app on each desktop also checks the window system, audio device, and platform security prompts.

## Prepare the draft

1. From the repository root, check the intended tag against the Cargo version and changelog with `GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v1.0.1 python scripts/package_release.py --notes`. Substitute the version you intend to release.
2. Create the tag on the commit containing the updated manifest, lockfile, and changelog, then push that tag to GitHub. GitHub Desktop can create and push tags.
3. Wait for **Build and package** to finish. It creates a draft under **Releases** with all fourteen downloads, SHA-256 checksums, and notes from the changelog. You can edit the draft before publishing. The draft is marked as a prerelease.
4. Confirm that the draft contains all fourteen downloads and that each works on its platform, then choose **Publish release**.

For the next version, update the Cargo manifest and lockfile, add an entry to the changelog, and create a new tag. If a draft already exists for a tag, the workflow leaves it in place. Download the checked archives from the Actions run if you need to update that draft by hand. If a published build needs replacing, attach the correction to a new version so people can identify exactly what they downloaded.
