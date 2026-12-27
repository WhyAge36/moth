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

The workspace has four crates: `moth-core` (accounts, IMAP, SMTP, the
store; no UI), `moth-ui` (the look shared by the apps: palette, fonts,
styles, windows without a title bar, toasts, hover hints, long lists),
`moth` (the mail app) and `silverfish` (the file browser, below).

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

## Silverfish

A keyboard-driven file browser in the same look: places on the left, the
folder in the middle, a preview on the right, the path along the bottom.
The preview shows a folder as the next column (entering it slides it
over), images (PNG, JPEG, GIF, WebP, BMP, TIFF, SVG) and the start of text
files, with code coloured; for the rest (PDFs, video, documents, HEIC
photos) it asks Quick Look on macOS, and on Linux shows the thumbnail
another app has cached.
`silverfish [path]` opens a folder, or a file's folder with it selected.

    cargo run -p silverfish
    nix build .#silverfish

With home-manager (the default module brings both apps):

```nix
programs.silverfish = {
  enable = true;
  favourites = [ "~" "~/Documents" "~/Programming" ];
  details = [ "size" "modified" ];    # columns at startup; i changes them
  editor = pkgs.neovim;                # what e opens files in (nvim by default)
  syntax.keyword = "#c678dd";          # code colours: keyword, function,
                                       # string, type, constant, comment
  defaultFileManager = true; # Linux: folders open in Silverfish
};
```

Its colours follow `programs.moth.theme` unless set. Without Nix, write
`~/.config/silverfish/config.toml` (`favourites`, `show_hidden`, `peek`,
`details`, `editor`, `terminal`, `[theme]`, `[syntax]`).

`e` opens a text file or a folder in the editor, in a new Ghostty window
started in the folder shown; `terminal` names another terminal (the editor
and the file go after its words), or `[ ]` for an editor with its own
window.

Peeking uses `peek`, found on PATH or in the Nix and Homebrew profiles, or
set as `programs.silverfish.peek = pkgs.peek;` (a path works too). Without
it, macOS's Quick Look opens directly, and on Linux the default app.

| Key | Action |
|---|---|
| `j` / `k`, arrows | next / previous item |
| `l`, `Enter` | enter a folder; on a file, peek at it with [peek](https://github.com/WhyAge36/peek) |
| `h` | up a level, with the folder you came from selected |
| `o` | open in the default app |
| `e` | edit: a text file or folder in nvim, in a new terminal window |
| `Shift`+`j` / `k` | select while moving; tap `Shift` alone to select or unselect one item |
| `Esc` | clear the selection (or close the filter or path) |
| `/` | filter this folder |
| `i` | detail columns: a panel where each column has a letter (`k` kind, `s` size, `m` modified, `c` created, `p` permissions); `i` or `Esc` closes it |
| `g` | type a path to go to |
| `1`-`9` | favourites |
| `.` | show or hide hidden items |
| `r` | rename (`Enter` to keep, `Esc` to leave it) |
| `n` | new folder, ready to name |
| `d` `d` | move to the bin: the first `d` asks, any other key takes it back |
| `y` / `p` | copy / paste here |
| hold `Space` | carry the selection: it lifts onto a card, walk with `h`/`j`/`k`/`l`, let go to move it into the folder you are in; `Esc` puts it back |
| `Esc` | also stops a copy or move under way |
| `u` | in the bin: put back where it came from |
| `E` | eject the drive this folder is on (removable drives also have a button) |

These act on the selection, or else the item under the cursor. A name
that is taken becomes "name 2". Folders update on their own when their
contents change.

The bin is the system's. On macOS, Silverfish notes where the items it
binned came from (in `~/.local/state/silverfish/bin`), since only Finder
keeps that otherwise; items binned elsewhere cannot be put back from
Silverfish. Showing the bin on macOS needs Full Disk Access; Silverfish
says so there, and `o` opens the setting.


## Later

Ideas kept for after v1:

- Configurable keys, set in the config (and from home-manager), for people
  who want other shortcuts than the defaults above.
