{ lib, stdenvNoCC }:

let
  cargo = lib.importTOML ../Cargo.toml;
in
stdenvNoCC.mkDerivation {
  pname = "herdr-app-needs-action-mod";
  version = cargo.workspace.package.version;

  src = lib.fileset.toSource {
    root = ../herdr-app;
    fileset = ../herdr-app;
  };

  dontBuild = true;

  installPhase = ''
    runHook preInstall
    mkdir -p $out/share/herdr-app
    cp -r mods $out/share/herdr-app/mods
    install -Dm644 keys.snippet.json $out/share/herdr-app/keys.snippet.json
    runHook postInstall
  '';

  passthru.modPath = "share/herdr-app/mods/needs-action";

  meta = {
    description = "herdr-app Agents mod that renders and toggles herdr.needs_review";
    homepage = cargo.workspace.package.repository;
    license = lib.licenses.mit;
    platforms = lib.platforms.all;
  };
}
