# Moth

A minimal, fast mail client for Linux and macOS. Rust, [iced](https://iced.rs), GPL-3.0-or-later.

Status: UI shell with demo mail. IMAP sync is not implemented yet.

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
| `j` / `k`, arrows | next / previous mail |
| `/` | search, `Esc` to close |
| `1`-`4` | inbox, sent, flagged, bin |
| `[` / `]` | previous / next profile (or swipe sideways on the header or profile bar) |
| `s` | flag |
| `d`, `Delete` | move to the server's bin |
| `r` / `f` / `c` | reply / forward / compose (not implemented yet) |
| `e` | reader full width |
