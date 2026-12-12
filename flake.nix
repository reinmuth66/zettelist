{
  description = "zettelist: Zettelkasten on Omnigraph の書き込みと整理の道具";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      systems = [ "aarch64-darwin" "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f system nixpkgs.legacyPackages.${system});

      # omnigraph は、ソースからのビルドが重いので、GitHub Release のビルド済みのものを使う。
      # 常駐のサーバー (dotfiles) と同じ版にそろえる
      omnigraphVersion = "0.18.0";
      omnigraphAssets = {
        aarch64-darwin = { name = "macos-arm64"; hash = "sha256-qPbI9W9RNNKmBRVmAXv+N5jEm9HwpbUrqSdz3SyLVZw="; };
        aarch64-linux = { name = "linux-arm64"; hash = "sha256-q1cp+hwCwftAfZQXnSiMKguzaaGQJQtznazdxaXbFhU="; };
        x86_64-linux = { name = "linux-x86_64"; hash = "sha256-WnQpOu0GyQ9DeD63D5o6VT4YUecvPSZ8ucLLPkn/GZc="; };
      };
      omnigraphFor = system: pkgs:
        let asset = omnigraphAssets.${system};
        in pkgs.stdenvNoCC.mkDerivation {
          pname = "omnigraph";
          version = omnigraphVersion;
          src = pkgs.fetchurl {
            url = "https://github.com/ModernRelay/omnigraph/releases/download/v${omnigraphVersion}/omnigraph-${asset.name}.tar.gz";
            inherit (asset) hash;
          };
          sourceRoot = ".";
          # Linux の配布物は共有ライブラリの場所を nix の中に書き換える
          nativeBuildInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.autoPatchelfHook ];
          buildInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.stdenv.cc.cc.lib ];
          # macOS では修正しない (strip などで署名を壊さない)
          dontFixup = pkgs.stdenv.hostPlatform.isDarwin;
          installPhase = ''
            runHook preInstall
            install -Dm755 -t $out/bin omnigraph omnigraph-server
            runHook postInstall
          '';
        };
    in
    {
      packages = forAllSystems (system: pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "zettelist";
          version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          # nix のビルドの中には omnigraph-server がないので、統合テストは流さない
          cargoTestFlags = [ "--lib" ];
          # backup のテストが git を呼ぶ
          nativeCheckInputs = [ pkgs.git ];
        };
      });

      devShells = forAllSystems (system: pkgs: {
        default = pkgs.mkShell {
          packages = [
            pkgs.cargo
            pkgs.rustc
            pkgs.clippy
            pkgs.rustfmt
            pkgs.rust-analyzer
            pkgs.ollama
            (omnigraphFor system pkgs)
          ];
        };
      });
    };
}
