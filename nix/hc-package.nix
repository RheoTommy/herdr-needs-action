{ lib, rustPlatform }:

let
  cargo = lib.importTOML ../Cargo.toml;
  crate = lib.importTOML ../crates/hc-needs-action/Cargo.toml;
  version = cargo.workspace.package.version;
in
rustPlatform.buildRustPackage {
  pname = "hc-needs-action";
  inherit version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;
  cargoBuildFlags = [
    "-p"
    "hc-needs-action"
  ];
  cargoTestFlags = [
    "-p"
    "needs-action"
    "-p"
    "hc-needs-action"
  ];

  meta = {
    description = crate.package.description;
    homepage = cargo.workspace.package.repository;
    license = lib.licenses.mit;
    mainProgram = "hc-needs-action";
    platforms = lib.platforms.linux ++ lib.platforms.darwin;
  };
}
