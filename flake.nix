{
  description = "A fast, customizable powerline status line for GitHub Copilot CLI";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
    # nixpkgs can ship an older Rust than rust-toolchain.toml asks for.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      inherit (nixpkgs) lib;

      # The systems that .github/workflows/nix.yml builds on.
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forEachSystem = f: lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      cargoToml = lib.importTOML ./Cargo.toml;
      rustVersion = (lib.importTOML ./rust-toolchain.toml).toolchain.channel;
    in
    {
      packages = forEachSystem (
        pkgs:
        let
          rust = (rust-overlay.lib.mkRustBin { } pkgs).stable.${rustVersion}.minimal;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rust;
            rustc = rust;
          };
        in
        {
          default = rustPlatform.buildRustPackage {
            pname = cargoToml.package.name;
            inherit (cargoToml.package) version;
            src = self;
            cargoLock.lockFile = ./Cargo.lock;

            # Keep the SQLite that rusqlite bundles: nixpkgs would look for a
            # system one.
            dontCargoUseSystemLibs = true;

            # ci.yml runs the tests; an install only needs the binary.
            doCheck = false;

            meta = {
              inherit (cargoToml.package) description;
              homepage = cargoToml.package.repository;
              license = lib.licenses.mit;
              mainProgram = cargoToml.package.name;
            };
          };
        }
      );

      apps = forEachSystem (pkgs: {
        default = {
          type = "app";
          program = lib.getExe self.packages.${pkgs.stdenv.hostPlatform.system}.default;
          meta.description = cargoToml.package.description;
        };
      });
    };
}
