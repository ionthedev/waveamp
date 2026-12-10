{
  description = "Waveamp desktop music player";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/d57af924f160a5084293c71c2043f058bd1cdb60";

  outputs = { nixpkgs, ... }: {
    packages = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ]
      (system:
        let
          pkgs = import nixpkgs { inherit system; };
          inherit (pkgs) lib;
          manifest = builtins.fromTOML (builtins.readFile ./Cargo.toml);
          graphics = with pkgs; [
            libglvnd libxkbcommon wayland libxcb
            xorg.libX11 xorg.libXcursor xorg.libXi xorg.libXrandr
          ];
          waveamp = pkgs.rustPlatform.buildRustPackage {
            pname = manifest.package.name;
            version = manifest.package.version;
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml ./Cargo.lock ./LICENSE ./assets ./src
                ./packaging/waveamp.desktop ./scripts/package_release.py
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            nativeBuildInputs = with pkgs; [ pkg-config makeWrapper python3 ];
            buildInputs = [ pkgs.alsa-lib ] ++ graphics;
            postInstall = ''
              install -Dm644 packaging/waveamp.desktop "$out/share/applications/waveamp.desktop"
              install -Dm644 LICENSE "$out/share/licenses/waveamp/LICENSE"
              python3 scripts/package_release.py --license-output "$out/share/licenses/waveamp"
              wrapProgram "$out/bin/waveamp" \
                --prefix LD_LIBRARY_PATH : "/run/opengl-driver/lib:${lib.makeLibraryPath graphics}"
            '';
            meta = {
              description = manifest.package.description;
              license = lib.licenses.mit;
              mainProgram = "waveamp";
              platforms = [ "x86_64-linux" "aarch64-linux" ];
            };
          };
        in {
          inherit waveamp;
          default = waveamp;
        });
  };
}
