<p align="center"><img src="assets/moth.png" alt="Moth icon" width="160"></p>

# Moth

A minimal, fast mail client for Linux and macOS. Rust, [iced](https://iced.rs), GPL-3.0-or-later.

Status: syncs the last `recent_days` of inbox, sent, drafts and bin over IMAP
into a local SQLite store; reading, flagging and deleting are sent back to the
server. New mail arrives within seconds over IMAP IDLE, and everything else
is synced every ten minutes. New mail, replies and forwards are written in Markdown in their own
window and sent over SMTP as plain text plus HTML, with attachments, and a copy
is saved to Sent. Closing an unsent mail saves it to the server's drafts, which
have their own folder. Without a config it shows demo mail.

## Develop

The workspace has two crates: `moth-core` (accounts, IMAP, SMTP, the
store; no UI) and `moth` (the app). The look (palette, fonts, styles,
windows without a title bar, toasts, hover hints, long lists) comes from
[Dusk](https://github.com/WhyAge36/dusk), shared with Silverfish.

    nix develop
    cargo run -p moth
    cargo test

## Install with home-manager

The package is a normal app: `Moth.app` on macOS (home-manager links it into
`~/Applications/Home Manager Apps`), and a desktop entry with icon on Linux.
`nix build` alone gives the same in `result/`.

```nix
# flake inputs
moth.url = "path:/path/to/moth";

# home-manager configuration
imports = [ inputs.moth.homeManagerModules.default ];
programs.moth.enable = true;

accounts.email.accounts.iCloud = {
  primary = true;
  address = "you@icloud.com";
  userName = "you@icloud.com";
  passwordCommand = "pass show mail/icloud";
  imap = { host = "imap.mail.me.com"; port = 993; };
  smtp = { host = "smtp.mail.me.com"; port = 587; tls.useStartTls = true; };
  folders = { sent = "Sent Messages"; trash = "Deleted Messages"; };
  moth.enable = true;
};
```

This writes `~/.config/moth/config.toml`. There are no in-app settings. Without
Nix, write that file by hand (see `config.example.toml`) and check it with
`cargo run -p moth-core --example check-config`.

## Keys

| Key | Action |
|---|---|
| `j` / `k`, arrows | next / previous mail (it counts as read after 1.5 s open) |
| `/` | search, `Esc` to close |
| `1`-`5` | inbox, sent, flagged, bin, drafts |
| `[` / `]` | previous / next profile (or swipe sideways on the header or profile bar) |
| `s` | flag |
| `u` | mark unread (or read again) |
| `z` | undo the last delete |
| `d`, `Delete` | move to the server's bin (the server empties it); drafts are deleted |
| `Enter` | edit the selected draft |
| `r` / `a` / `f` / `c` | reply / reply all / forward / new mail, each in its own window |
| `Cmd`+`Enter` | send (in a compose window) |
| `Tab` / `Shift`+`Tab` | next / previous field in compose (takes an address suggestion when one shows) |
| `Esc`, `Cmd`+`W` | close the compose window; asks to save or discard if anything was written |

## Siblings

[Silverfish](https://github.com/WhyAge36/silverfish), a keyboard-driven
file browser, shares Moth's look through
[Dusk](https://github.com/WhyAge36/dusk). To work on Dusk and Moth
together, point Moth at a local checkout in `.cargo/config.toml` (not
committed):

```toml
[patch."https://github.com/WhyAge36/dusk"]
dusk = { path = "../Dusk" }
```

## Later

Ideas kept for after v1:

- Configurable keys, set in the config (and from home-manager), for people
  who want other shortcuts than the defaults above.
