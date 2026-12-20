# herdr-needs-action

Marks an agent pane or terminal as needing review when the agent finishes its
work or stops with an error. The mark stays until the agent starts working
again or you clear it yourself.

Built-in `done` indicators clear as soon as you view the terminal. That works
well as an unread marker, but it cannot track work that you have seen and still
need to handle. This mark persists across viewing.

This repository supports both:

- **`herdr-core` (`hc`) + `herdr-app`** — a persistent server-side watcher
  (`hc-needs-action`) that maintains the `herdr.needs_review` terminal label,
  and a dedicated `herdr-app` Agents sidebar mod (`herdr-app/mods/needs-action`).
- **Legacy `herdr` (0.9.5+)** — the original `herdr` plugin (`herdr-needs-action`).

## How the mark works

| What happens in the agent | Mark |
| :--- | :--- |
| The agent transitions from `working` to `idle`, `done`, or `error` | Set |
| The agent starts `working` | Cleared |
| You view the pane (`done` → `idle`) | Kept |
| The agent asks a question (`blocked`) | Kept |
| You decline the question (`blocked` → `idle`) | Not set |
| You toggle the mark manually (`Alt+A` or command palette) | Toggled |

---

## `herdr-core` + `herdr-app`

### 1. Server-side watcher (`hc-needs-action`)

`hc-needs-action` subscribes to `hc events --json` on the host running
`herdr-core` and sets or clears `herdr.needs_review=1` on local live terminals.
Because the label lives in `herdr-core`, the mark stays accurate even while
`herdr-app` is closed or sleeping and syncs across connected clients.

Build or run with Nix:

```sh
nix build github:RheoTommy/herdr-needs-action#hc-needs-action
./result/bin/hc-needs-action --help
```

Options:

- `--hc <PATH>` — path to `hc` (defaults to `$HC_BIN`, then `hc` on `PATH`)
- `--label <KEY>` — terminal label key (defaults to `herdr.needs_review`)
- `--include-remote` — also watch terminals on connected remote machines

In NixOS / Home Manager, run `hc-needs-action` as a persistent `systemd --user`
service:

```nix
systemd.user.services.hc-needs-action = {
  Unit.Description = "Maintain herdr.needs_review labels on herdr-core terminals";
  Service = {
    ExecStart = "${lib.getExe inputs.herdr-needs-action.packages.${system}.hc-needs-action} --hc ${lib.getExe' herdrCore "hc"}";
    Restart = "on-failure";
    RestartSec = 2;
  };
  Install.WantedBy = [ "default.target" ];
};
```

### 2. Client-side `herdr-app` mod (`herdr-app/mods/needs-action`)

The `needs-action` mod replaces only the `agents` block in a `herdr-app`
layout, so it stays independent from Spaces customizations:

- Renders a single `#d20f39` `⚑` badge for marked agents (no GUI click toggle).
- Shows marked `idle` agents in a visible **Needs review** section in Priority
  view instead of collapsing them under **Idle**.
- Exposes `needs-action.toggle-needs-review` in the command palette and via
  `Alt+A`.

Install on the `herdr-app` client machine:

1. Copy the mod into `~/.config/herdr-app/mods/` (or install from
   `nix build github:RheoTommy/herdr-needs-action#herdr-app-mod`):

   ```sh
   cp -r herdr-app/mods/needs-action ~/.config/herdr-app/mods/
   ```

2. Point the `id: "agents"` block in your `herdr-app` layout JSON (cloned from
   the shipped `main` layout) to the mod:

   ```json
   {
     "id": "agents",
     "type": "block",
     "size": { "weight": 1 },
     "min": 90,
     "content": { "mod": "needs-action" }
   }
   ```

3. Merge `alt-a` from `herdr-app/keys.snippet.json` into
   `~/.config/herdr-app/keys.json`:

   ```sh
   jq '.global["alt-a"] = "needs-action.toggle-needs-review"' ~/.config/herdr-app/keys.json > /tmp/keys.json && mv /tmp/keys.json ~/.config/herdr-app/keys.json
   ```

4. Validate and reload:

   ```sh
   herdr-app check ~/.config/herdr-app/mods/needs-action
   herdr-app status
   ```

---

## Legacy `herdr` (0.9.5+) plugin

The mark is stored as a pane token named `needs_action`. `herdr` discards a
pane's tokens when the pane closes and does not restore them after a server
restart.

### Install

With Nix (default package installs under `share/herdr-plugins/needs-action`):

```sh
herdr plugin link "$(nix build github:RheoTommy/herdr-needs-action --print-out-paths)/share/herdr-plugins/needs-action"
```

Or from GitHub (requires Cargo on `PATH`):

```sh
herdr plugin install RheoTommy/herdr-needs-action
```

### Show the mark

Add `$needs_action` to `[ui.sidebar.agents]` in `herdr`'s `config.toml`:

```toml
[ui.sidebar.agents]
rows = [
  ["state_icon", "machine", "workspace", "tab"],
  ["agent", { token = "$needs_action", fg = "#d20f39", bold = true }],
]
```

Bind a key to toggle the mark (`mark` and `clear` actions are also available):

```toml
[[keys.command]]
key = "prefix+shift+a"
type = "plugin_action"
command = "rheotommy.needs-action.toggle"
description = "toggle the needs-action mark"
```

To customize the glyph (default `⚑`), write `label = "needs action"` in
`$(herdr plugin config-dir rheotommy.needs-action)/config.toml`.

---

## Develop

This repository is a Cargo workspace with three crates plus the `herdr-app` mod:

- `crates/needs-action` — pure state machine (`Pane::observe`) shared by both
  backends.
- `crates/hc-needs-action` — `herdr-core` watcher daemon.
- `crates/herdr-needs-action` — legacy `herdr` plugin command.
- `herdr-app/mods/needs-action` — `herdr-app` Agents sidebar mod.

`nix develop` provides Cargo, `herdr`, `herdr-core` (`hc`), and `jq`:

- `cargo test` runs all unit tests.
- `nix flake check` builds all packages and runs both `tests/integration.sh`
  (legacy `herdr`) and `tests/hc-integration.sh` (`herdr-core`).
