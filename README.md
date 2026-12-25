# Moth

A minimal, fast mail client for Linux and macOS. Rust, [iced](https://iced.rs), GPL-3.0-or-later.

Status: syncs the last `recent_days` of inbox, sent and bin over IMAP into a
local SQLite store; reading, flagging and deleting are sent back to the server.
New mail, replies and forwards are sent over SMTP from their own window, and a
copy is saved to Sent. Without a config it shows demo mail.

## Develop

    nix develop
    cargo run -p moth
    cargo test

## Install with home-manager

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
| `j` / `k`, arrows | next / previous mail (opening marks it read) |
| `/` | search, `Esc` to close |
| `1`-`4` | inbox, sent, flagged, bin |
| `[` / `]` | previous / next profile (or swipe sideways on the header or profile bar) |
| `s` | flag |
| `d`, `Delete` | move to the server's bin (the server empties it) |
| `r` / `a` / `f` / `c` | reply / reply all / forward / new mail, each in its own window |
| `Cmd`+`Enter` | send (in a compose window) |
| `Esc`, `Cmd`+`W` | close the compose window (discards it) |
| `e` | reader full width |
