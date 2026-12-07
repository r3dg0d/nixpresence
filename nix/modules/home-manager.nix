{ config, lib, pkgs, ... }:
let
  cfg = config.services.nixpresence;
  widget = config.programs.nixpresence.widget;
in
{
  options = {
    services.nixpresence = {
      enable = lib.mkEnableOption "nixpresence user daemon";
      package = lib.mkOption {
        type = lib.types.package;
        default = pkgs.nixpresence or (pkgs.callPackage ../../packaging/nix/package.nix { });
        description = "Package used by the daemon and optional iNiR widget.";
      };
    };
    programs.nixpresence.widget.enable = lib.mkEnableOption "the optional NixPresence iNiR widget without starting the daemon";
  };

  config = lib.mkMerge [
    (lib.mkIf (cfg.enable || widget.enable) {
      home.packages = [ cfg.package ];
    })
    (lib.mkIf widget.enable {
      assertions = [
        {
          assertion = config.xdg.enable;
          message = "The NixPresence iNiR widget requires xdg.enable = true.";
        }
      ];
      xdg.configFile."inir/widgets/nixpresence" = {
        source = "${cfg.package}/share/nixpresence/widgets/nixpresence";
        force = false;
        recursive = false;
      };
    })
    (lib.mkIf cfg.enable {
      systemd.user.services.nixpresence = {
        Unit = {
          Description = "nixpresence VRChat chatbox + Discord presence";
          After = [ "graphical-session.target" ];
          PartOf = [ "graphical-session.target" ];
        };
        Service = {
          ExecStart = "${cfg.package}/bin/nixpresence daemon";
          Restart = "on-failure";
          RestartSec = "3";
          NoNewPrivileges = true;
        };
        Install.WantedBy = [ "graphical-session.target" ];
      };
    })
  ];
}
