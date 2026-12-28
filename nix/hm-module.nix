# home-manager module. Accounts come from home-manager's standard
# `accounts.email.accounts`; enable Moth per account with `moth.enable = true`.
self:
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.programs.moth;
  toml = pkgs.formats.toml { };

  enabledAccounts = lib.filterAttrs (_: a: a.moth.enable) config.accounts.email.accounts;

  security = tls: if tls.useStartTls then "starttls" else "tls";

  server =
    name: kind: s: defaults:
    assert lib.assertMsg (s != null) "moth: account \"${name}\" has no ${kind} settings";
    assert lib.assertMsg s.tls.enable "moth: account \"${name}\" must use TLS for ${kind}";
    {
      inherit (s) host;
      port =
        if s.port != null then
          s.port
        else if s.tls.useStartTls then
          defaults.starttls
        else
          defaults.tls;
      security = security s.tls;
    };

  toAccount =
    name: a:
    assert lib.assertMsg (
      a.passwordCommand != null
    ) "moth: account \"${name}\" needs passwordCommand (passwords never go in the Nix store)";
    {
      inherit name;
      inherit (a) address;
      # home-manager keeps the command as a list of words (a string is split
      # at spaces). Words with spaces in them were written as a list on
      # purpose and are quoted; otherwise the words are joined back, so a
      # string with a pipe in it still works as written.
      password_command =
        let
          words = lib.toList a.passwordCommand;
        in
        if lib.any (lib.hasInfix " ") words then
          lib.escapeShellArgs words
        else
          lib.concatStringsSep " " words;
      imap = server name "imap" a.imap {
        tls = 993;
        starttls = 143;
      };
      smtp = server name "smtp" a.smtp {
        tls = 465;
        starttls = 587;
      };
      folders = {
        inherit (a.folders)
          inbox
          sent
          drafts
          trash
          ;
      };
    }
    # TOML has no null, so optional values are left out when unset.
    // lib.optionalAttrs (a.realName != null) { real_name = a.realName; }
    // lib.optionalAttrs (a.userName != null) { user_name = a.userName; };
in
{
  options = {
    programs.moth = {
      enable = lib.mkEnableOption "Moth, a minimal mail client";

      package = lib.mkOption {
        type = lib.types.package;
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
        defaultText = lib.literalExpression "moth.packages.\${system}.default";
        description = "The Moth package to install.";
      };

      settings = lib.mkOption {
        type = lib.types.submodule {
          freeformType = toml.type;
          options.recent_days = lib.mkOption {
            type = lib.types.ints.positive;
            default = 90;
            description = "Days of mail kept locally. Older mail is fetched on demand.";
          };
        };
        default = { };
        description = "Written to the [settings] table of Moth's config.";
      };

      theme = lib.mkOption {
        type = lib.types.submodule {
          options =
            lib.genAttrs
              [
                "background"
                "surface"
                "text"
                "muted"
                "faint"
                "accent"
                "error"
              ]
              (
                name:
                lib.mkOption {
                  type = lib.types.nullOr (lib.types.strMatching "#?[0-9a-fA-F]{6}");
                  default = null;
                  example = "#3ec6ff";
                  description = "The ${name} colour, as #rrggbb. Unset keeps Moth's own.";
                }
              );
        };
        default = { };
        example = lib.literalExpression ''
          {
            background = "#181a1f";
            surface = "#1f2329";
            accent = "#78baff";
          }
        '';
        description = ''
          Moth's colours. Hover and selection shades are mixed from surface
          and text, so a few base colours are enough.
        '';
      };
    };

    accounts.email.accounts = lib.mkOption {
      type = lib.types.attrsOf (
        lib.types.submodule {
          options.moth.enable = lib.mkEnableOption "this account in Moth";
        }
      );
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    xdg.configFile."moth/config.toml".source = toml.generate "moth-config.toml" {
      inherit (cfg) settings;
      theme = lib.filterAttrs (_: v: v != null) cfg.theme;
      account = lib.mapAttrsToList toAccount enabledAccounts;
    };
  };
}
