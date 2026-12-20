{
  runCommand,
  bashInteractive,
  coreutils,
  gnugrep,
  jq,
  herdr-core,
  watcher,
}:

runCommand "hc-needs-action-integration"
  {
    nativeBuildInputs = [
      bashInteractive
      coreutils
      gnugrep
      herdr-core
      jq
    ];
    SHELL = "${bashInteractive}/bin/bash";
  }
  ''
    bash ${../tests/hc-integration.sh} ${watcher}/bin/hc-needs-action
    touch $out
  ''
