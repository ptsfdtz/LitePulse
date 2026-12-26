//! Executable basenames only. Match whole names so e.g. a launcher or a
//! browser's GPU child does not get identified by a substring.
#[derive(PartialEq, Eq)]
pub(super) enum AppKind {
    Browser,
    Player,
    Desktop,
    Editor,
    Studio,
    Game,
    Downloader,
    Other,
}

impl AppKind {
    #[rustfmt::skip]
    pub(super) fn identify(name: &str) -> Self {
        match name.strip_suffix(".exe").unwrap_or(name) {
            "chrome" | "google chrome" | "msedge" | "microsoft edge" | "firefox" | "safari"
            | "brave" | "brave browser" | "opera" | "vivaldi" | "chromium" | "arc"
            | "iexplore" | "360chrome" | "360se" | "qqbrowser" | "zen" => Self::Browser,

            "vlc" | "mpv" | "iina" | "potplayermini64" | "potplayermini" | "wmplayer"
            | "mediaplayer" | "microsoft.media.player" | "mpc-hc64" | "mpc-be64"
            | "quicktime player" | "bilibili" | "iqiyivideo" | "qqlive" | "netflix" => Self::Player,

            "explorer" | "finder" | "dwm" | "applicationframehost" | "steam" | "steamwebhelper"
            | "epicgameslauncher" | "battle.net" | "wegame" | "riotclientux" | "leagueclientux"
            | "wallpaper32" | "wallpaper64" | "discord" | "wechat" | "weixin" | "qq"
            | "teams" | "ms-teams" | "zoom" | "wemeetapp" | "powerpnt" | "excel" | "winword"
            | "wps" | "keynote" | "soffice.bin" | "notepad" | "notepad++" => Self::Desktop,

            "code" | "visual studio code" | "code - insiders" | "cursor" | "windsurf" | "codex"
            | "zed" | "devenv" | "idea" | "idea64" | "clion64" | "clion" | "goland64"
            | "webstorm64" | "pycharm64" | "pycharm" | "rider64" | "studio64" | "android studio"
            | "xcode" | "eclipse" | "sublime_text" | "sublime text" | "vim" | "nvim" | "emacs"
            | "windowsterminal" | "powershell" | "pwsh" | "cmd" | "terminal" | "iterm2"
            | "gnome-terminal-server" | "konsole" | "alacritty" | "kitty" => Self::Editor,

            "blender" | "photoshop" | "illustrator" | "afterfx" | "adobe premiere pro"
            | "premiere" | "resolve" | "davinci resolve" | "final cut pro" | "maya" | "3dsmax"
            | "cinema 4d" | "houdini" | "lightroom" | "indesign" | "clipstudiopaint" | "gimp"
            | "krita" | "inkscape" | "figma" | "sketchup" | "acad" | "capcut" | "jianyingpro"
            | "obs64" | "obs" | "unity" | "unrealeditor" | "godot" => Self::Studio,
            app if app.starts_with("adobe photoshop") || app.starts_with("adobe premiere pro ")
                => Self::Studio,

            "cs2" | "dota2" | "league of legends" | "overwatch" | "r5apex" | "tslgame"
            | "genshinimpact" | "yuanshen" | "starrail" | "zenlesszonezero" | "eldenring"
            | "gta5" | "gta5_enhanced" | "cyberpunk2077" | "minecraft.windows" | "wow"
            | "ffxiv_dx11" | "warframe.x64" | "robloxplayerbeta" | "narakabladepoint"
            | "crossfire" | "dnf" | "dnfchina" | "terraria" | "war3" | "starcraft"
            | "thewitcher3" | "witcher3" | "sekiro" | "hollow_knight" => Self::Game,
            app if app.ends_with("-win64-shipping") => Self::Game,

            "thunder" | "thunderstart" | "qbittorrent" | "transmission" | "aria2c" | "idman"
            | "baidunetdisk" | "motrix" | "fdm" | "folx" => Self::Downloader,
            _ => Self::Other,
        }
    }
}
