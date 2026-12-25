{
  description = "Turn flake.lock diffs into readable changelogs";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "aarch64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      cargo = (fromTOML (builtins.readFile ./Cargo.toml)).package;
    in
    {
      packages = forAllSystems (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = cargo.name;
          inherit (cargo) version;
          src = self;
          cargoLock.lockFile = ./Cargo.lock;
          nativeCheckInputs = [ pkgs.git ];
          # The tests talk to a server on localhost.
          __darwinAllowLocalNetworking = true;
          meta = {
            inherit (cargo) description;
            homepage = cargo.repository;
            license = pkgs.lib.licenses.mit;
            mainProgram = cargo.name;
          };
        };
      });
    };
}
