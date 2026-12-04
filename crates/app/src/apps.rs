//! Per-app rules (SPEC §9): a rule matches on the product name (from the exe's version
//! resource), the exe name, the window class and an optional title substring; the first match
//! wins; the user's rules come before the shipped defaults. Modes Off / Correct / Link (Predict
//! and Both arrive with M5). Games are decided by process before any UIA call, and the hook is
//! uninstalled while one is in front, unless the game is World of Warcraft under the user's
//! "Correct via link" rule (docs/WOW-LINK.md): then the hook stays in and the context thread
//! checks the addon's strip instead of UIA.
//! Pure parts (tested): matching, precedence, the app key, the defaults, the WoW link rules.
//! Doc: docs/APP.md.

use engine::FieldKind;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Mode {
    Off,
    #[default]
    Correct,
    /// Arrives with M5 (ghost text): treated as Off for corrections.
    Predict,
    /// Arrives with M5: corrections on.
    Both,
    /// "Correct via link": corrections only while the WinAutocorrectLink addon's strip says a
    /// chat box has the keyboard and shows the word being typed (WoW; docs/WOW-LINK.md).
    Link,
}

impl Mode {
    /// Keys are decoded and words may be corrected (the link mode still has its own check).
    pub fn corrects(self) -> bool {
        matches!(self, Mode::Correct | Mode::Both | Mode::Link)
    }

    /// Every correction waits for the addon's strip.
    pub fn via_link(self) -> bool {
        self == Mode::Link
    }

    /// The words the pages and the tray use.
    pub fn words(self) -> &'static str {
        match self {
            Mode::Off | Mode::Predict => "off",
            Mode::Correct | Mode::Both => "correct",
            Mode::Link => "correct via link",
        }
    }
}

/// Why a shipped rule exists (the Apps page groups by it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RuleKind {
    #[default]
    User,
    /// Full unhook while in front.
    Game,
    PasswordManager,
    /// RDP, VMs: the keys go to another machine.
    Remote,
    /// Lock screen, UAC.
    System,
    /// Off by default, one click to enable.
    Terminal,
    Editor,
    /// A chat box where Enter sends.
    Chat,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Rule {
    pub product: Option<String>,
    pub exe: Option<String>,
    pub class: Option<String>,
    /// A substring of the window title (case-insensitive).
    pub title: Option<String>,
    pub mode: Mode,
    pub kind: RuleKind,
}

impl Rule {
    pub fn exe(exe: &str, mode: Mode, kind: RuleKind) -> Rule {
        Rule { exe: Some(exe.to_string()), mode, kind, ..Default::default() }
    }

    pub fn product(product: &str, mode: Mode, kind: RuleKind) -> Rule {
        Rule { product: Some(product.to_string()), mode, kind, ..Default::default() }
    }

    /// Every set field must match (case-insensitive; title by substring).
    pub fn matches(&self, id: &AppId) -> bool {
        let eq = |want: &Option<String>, have: &str| want.as_deref().is_none_or(|w| !w.is_empty() && w.eq_ignore_ascii_case(have));
        if self.product.is_none() && self.exe.is_none() && self.class.is_none() && self.title.is_none() {
            return false;
        }
        eq(&self.product, id.product) && eq(&self.exe, id.exe) && eq(&self.class, id.class) && self.title.as_deref().is_none_or(|t| !t.is_empty() && id.title.to_lowercase().contains(&t.to_lowercase()))
    }

    /// The words the tray and the Apps page show for the rule's target.
    pub fn label(&self) -> String {
        self.product.clone().or_else(|| self.exe.clone()).or_else(|| self.class.clone()).or_else(|| self.title.clone()).unwrap_or_default()
    }
}

/// What the context thread knows about the window in front.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppId<'a> {
    pub product: &'a str,
    pub exe: &'a str,
    pub class: &'a str,
    pub title: &'a str,
}

/// The per-app key for the engine's lexicons and the tray: product name, else exe, else class.
/// A product name shared by many programs says nothing about which app is in front: every
/// built-in Windows program is "Microsoft® Windows® Operating System" (Notepad, cmd, mstsc…),
/// and runtimes name themselves. Such a name counts as no product name, so the exe decides.
pub fn specific_product(product: &str) -> &str {
    let p = product.to_lowercase();
    const GENERIC: &[&str] = &["operating system", "java(tm) platform", "java platform", "python", "electron", "node.js", "microsoft .net framework", ".net"];
    if GENERIC.iter().any(|g| p == *g || (g.len() > 8 && p.contains(g))) { "" } else { product }
}

pub fn app_key(id: &AppId) -> String {
    [id.product, id.exe, id.class].iter().find(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_default()
}

/// The rule that applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub mode: Mode,
    pub kind: RuleKind,
    pub field: FieldKind,
    /// Index into the user's rules, if one of them matched (else a default or none).
    pub user_rule: Option<usize>,
}

impl Resolved {
    /// A game in front: the hook comes out.
    pub fn unhook(&self) -> bool {
        self.kind == RuleKind::Game && !self.mode.corrects()
    }
}

/// First match wins: the user's rules, then the defaults.
pub fn resolve(user: &[Rule], defaults: &[Rule], id: &AppId) -> Resolved {
    if let Some((i, r)) = user.iter().enumerate().find(|(_, r)| r.matches(id)) {
        return Resolved { mode: r.mode, kind: r.kind, field: field_of(r.kind, r.mode), user_rule: Some(i) };
    }
    if let Some(r) = defaults.iter().find(|r| r.matches(id)) {
        return Resolved { mode: r.mode, kind: r.kind, field: field_of(r.kind, r.mode), user_rule: None };
    }
    Resolved { mode: Mode::Correct, kind: RuleKind::User, field: FieldKind::Text, user_rule: None }
}

/// The link corrects chat boxes (Enter sends: the model empties after Enter).
fn field_of(kind: RuleKind, mode: Mode) -> FieldKind {
    match kind {
        _ if mode.via_link() => FieldKind::Chat,
        RuleKind::Chat => FieldKind::Chat,
        RuleKind::Terminal | RuleKind::Editor => FieldKind::Code,
        _ => FieldKind::Text,
    }
}

/// The game's executables (the Forever client is `Wow.exe`).
pub const WOW_EXES: [&str; 4] = ["Wow.exe", "WowClassic.exe", "WowT.exe", "WowB.exe"];

/// A user rule that puts a WoW executable in link mode.
fn is_wow_link_rule(r: &Rule) -> bool {
    r.mode.via_link() && r.exe.as_deref().is_some_and(|e| WOW_EXES.iter().any(|w| w.eq_ignore_ascii_case(e)))
}

/// World of Warcraft is set to "Correct via link" (a user rule per game exe).
pub fn wow_link_on(rules: &[Rule]) -> bool {
    WOW_EXES.iter().all(|w| rules.iter().any(|r| is_wow_link_rule(r) && r.exe.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(w))))
}

/// Turn the WoW link on (one `Link` rule per game exe in front of the user's rules, kind Game so
/// the Apps page groups them with the games) or off (those rules go; the shipped default, Off
/// with the hook out, applies again). Other rules are left alone.
pub fn set_wow_link(rules: &mut Vec<Rule>, on: bool) {
    rules.retain(|r| !is_wow_link_rule(r));
    if on {
        for w in WOW_EXES.iter().rev() {
            rules.insert(0, Rule::exe(w, Mode::Link, RuleKind::Game));
        }
    }
}

/// The shipped defaults (SPEC §9, M2 plan "Per-app rules").
pub fn defaults() -> Vec<Rule> {
    use Mode::*;
    use RuleKind::*;
    let mut v = Vec::new();
    for exe in ["Wow.exe", "WowClassic.exe", "WowT.exe", "WowB.exe", "Overwatch.exe", "Diablo IV.exe", "HearthstoneBeta.exe", "Hearthstone.exe", "StarCraft II.exe", "FortniteClient-Win64-Shipping.exe", "League of Legends.exe", "VALORANT-Win64-Shipping.exe", "cs2.exe", "dota2.exe", "RocketLeague.exe", "Minecraft.Windows.exe", "javaw.exe", "eldenring.exe", "GTA5.exe", "r5apex.exe", "destiny2.exe", "Baldur's Gate 3", "bg3.exe", "bg3_dx11.exe", "Cyberpunk2077.exe", "witcher3.exe", "ffxiv_dx11.exe", "PathOfExile.exe", "PathOfExileSteam.exe", "Warframe.x64.exe", "steam.exe", "EpicGamesLauncher.exe", "upc.exe", "UbisoftConnect.exe", "Origin.exe", "EADesktop.exe", "GalaxyClient.exe", "RiotClientUx.exe"] {
        v.push(Rule::exe(exe, Off, Game));
    }
    // (Battle.net renames its exe while it updates: the product name is what holds)
    v.push(Rule::product("Battle.net", Off, Game));
    v.push(Rule::exe("Battle.net.exe", Off, Game));
    v.push(Rule::exe("Battle.net Launcher.exe", Off, Game));
    for exe in ["KeePass.exe", "KeePassXC.exe", "1Password.exe", "Bitwarden.exe", "Enpass.exe", "Dashlane.exe", "LastPass.exe", "NordPass.exe", "ProtonPass.exe"] {
        v.push(Rule::exe(exe, Off, PasswordManager));
    }
    for exe in ["mstsc.exe", "msrdc.exe", "vmware.exe", "vmware-vmx.exe", "VirtualBox.exe", "VirtualBoxVM.exe", "vmconnect.exe", "AnyDesk.exe", "TeamViewer.exe", "parsecd.exe", "moonlight.exe"] {
        v.push(Rule::exe(exe, Off, Remote));
    }
    // (explorer.exe: file rename boxes, the address bar and search hold names and paths, never
    // prose; the Start menu and Windows Search are search boxes)
    for exe in ["LockApp.exe", "consent.exe", "LogonUI.exe", "CredentialUIBroker.exe", "explorer.exe", "SearchApp.exe", "SearchUI.exe", "SearchHost.exe", "StartMenuExperienceHost.exe"] {
        v.push(Rule::exe(exe, Off, System));
    }
    for exe in ["WindowsTerminal.exe", "conhost.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "wezterm-gui.exe", "alacritty.exe", "mintty.exe", "putty.exe", "WindowsTerminalPreview.exe", "OpenConsole.exe"] {
        v.push(Rule::exe(exe, Off, Terminal));
    }
    for exe in ["Code.exe", "Code - Insiders.exe", "devenv.exe", "idea64.exe", "pycharm64.exe", "clion64.exe", "rider64.exe", "webstorm64.exe", "goland64.exe", "phpstorm64.exe", "rustrover64.exe", "datagrip64.exe", "studio64.exe", "sublime_text.exe", "zed.exe", "nvim-qt.exe", "neovide.exe", "gvim.exe", "Cursor.exe", "windsurf.exe"] {
        v.push(Rule::exe(exe, Off, Editor));
    }
    // (chat boxes: Enter sends, lines are messages; Notepad++ is prose, left on)
    for exe in ["Discord.exe", "DiscordPTB.exe", "DiscordCanary.exe", "slack.exe", "ms-teams.exe", "Teams.exe", "Telegram.exe", "WhatsApp.exe", "Signal.exe", "Element.exe"] {
        v.push(Rule::exe(exe, Correct, Chat));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id<'a>(product: &'a str, exe: &'a str, class: &'a str, title: &'a str) -> AppId<'a> {
        AppId { product, exe, class, title }
    }

    #[test]
    fn games_password_managers_and_terminals_are_off_by_default_and_names_hold_through_renames() {
        let d = defaults();
        let wow = resolve(&[], &d, &id("World of Warcraft", "Wow.exe", "waApplication Window", "World of Warcraft"));
        assert_eq!(wow.mode, Mode::Off);
        assert!(wow.unhook(), "a game in front: the hook comes out");
        let bnet = resolve(&[], &d, &id("Battle.net", "temp_abc (1).exe", "Qt5151QWindowIcon", "Battle.net"));
        assert!(bnet.unhook(), "Battle.net under its update name");
        let kp = resolve(&[], &d, &id("KeePassXC", "keepassxc.exe", "Qt5", ""));
        assert_eq!((kp.mode, kp.kind), (Mode::Off, RuleKind::PasswordManager));
        assert!(!kp.unhook(), "only games unhook");
        let term = resolve(&[], &d, &id("Windows Terminal", "WindowsTerminal.exe", "CASCADIA_HOSTING_WINDOW_CLASS", ""));
        assert_eq!((term.mode, term.kind, term.field), (Mode::Off, RuleKind::Terminal, FieldKind::Code));
        let npp = resolve(&[], &d, &id("Notepad++", "notepad++.exe", "Notepad++", ""));
        assert_eq!(npp.mode, Mode::Correct, "Notepad++ is prose too");
        let discord = resolve(&[], &d, &id("Discord", "Discord.exe", "Chrome_WidgetWin_1", "Discord"));
        assert_eq!((discord.mode, discord.field), (Mode::Correct, FieldKind::Chat));
        let unknown = resolve(&[], &d, &id("Notepad", "notepad.exe", "Notepad", "Untitled - Notepad"));
        assert_eq!(unknown, Resolved { mode: Mode::Correct, kind: RuleKind::User, field: FieldKind::Text, user_rule: None });
    }

    #[test]
    fn the_users_rules_win_and_the_first_match_counts() {
        let d = defaults();
        let user = vec![Rule::exe("Code.exe", Mode::Correct, RuleKind::Editor), Rule { title: Some("private".into()), mode: Mode::Off, ..Default::default() }, Rule::exe("notepad.exe", Mode::Off, RuleKind::User)];
        let code = resolve(&user, &d, &id("Visual Studio Code", "Code.exe", "Chrome_WidgetWin_1", "main.rs"));
        assert_eq!((code.mode, code.user_rule), (Mode::Correct, Some(0)), "one click enabled the editor");
        let private = resolve(&user, &d, &id("Firefox", "firefox.exe", "MozillaWindowClass", "Mail - Private Browsing"));
        assert_eq!((private.mode, private.user_rule), (Mode::Off, Some(1)), "a title substring, case-insensitive");
        let np = resolve(&user, &d, &id("Notepad", "NOTEPAD.EXE", "Notepad", ""));
        assert_eq!(np.user_rule, Some(2), "exe names compare case-insensitively");
        let np2 = resolve(&[Rule::exe("notepad.exe", Mode::Correct, RuleKind::User), Rule::exe("notepad.exe", Mode::Off, RuleKind::User)], &d, &id("", "notepad.exe", "", ""));
        assert_eq!(np2.mode, Mode::Correct, "first match wins");
        assert!(!Rule::default().matches(&id("x", "y", "z", "t")), "an empty rule matches nothing");
    }

    #[test]
    fn a_generic_product_name_counts_as_none() {
        assert_eq!(specific_product("Microsoft® Windows® Operating System"), "");
        assert_eq!(specific_product("Java(TM) Platform SE 8"), "");
        assert_eq!(specific_product("Electron"), "");
        assert_eq!(specific_product("Discord"), "Discord");
        assert_eq!(specific_product("Microsoft Word"), "Microsoft Word");
        assert_eq!(specific_product("Python"), "");
    }

    #[test]
    fn the_app_key_is_the_product_then_the_exe_then_the_class() {
        assert_eq!(app_key(&id("Discord", "Discord.exe", "Chrome_WidgetWin_1", "")), "Discord");
        assert_eq!(app_key(&id("", "Discord.exe", "Chrome_WidgetWin_1", "")), "Discord.exe");
        assert_eq!(app_key(&id("", "", "Chrome_WidgetWin_1", "")), "Chrome_WidgetWin_1");
        assert_eq!(Rule::product("Battle.net", Mode::Off, RuleKind::Game).label(), "Battle.net");
    }

    #[test]
    fn rules_round_trip_through_json_with_defaults_for_missing_fields() {
        let r: Rule = serde_json::from_str(r#"{"exe":"Wow.exe","mode":"Off"}"#).unwrap();
        assert_eq!(r, Rule::exe("Wow.exe", Mode::Off, RuleKind::User));
        let text = serde_json::to_string(&defaults()[0]).unwrap();
        assert_eq!(serde_json::from_str::<Rule>(&text).unwrap(), defaults()[0]);
        assert!(Mode::Both.corrects() && !Mode::Predict.corrects());
    }

    #[test]
    fn the_link_mode_round_trips_and_old_files_still_load() {
        let link = Rule::exe("Wow.exe", Mode::Link, RuleKind::Game);
        let text = serde_json::to_string(&link).unwrap();
        assert!(text.contains(r#""mode":"Link""#), "{text}");
        assert_eq!(serde_json::from_str::<Rule>(&text).unwrap(), link);
        // a settings file from before the link mode: the rules load as they were
        let old = r#"{"enabled":true,"rules":[{"exe":"Wow.exe","mode":"Off","kind":"Game"},{"product":"Discord","mode":"Correct"}]}"#;
        let s = crate::settings::Settings::from_bytes(old.as_bytes());
        assert_eq!(s.rules.len(), 2);
        assert_eq!(s.rules[0].mode, Mode::Off);
        assert_eq!(s.rules[1].mode, Mode::Correct);
        assert!(!wow_link_on(&s.rules));
        assert!(Mode::Link.corrects() && Mode::Link.via_link() && !Mode::Correct.via_link());
        assert_eq!(Mode::Link.words(), "correct via link");
    }

    #[test]
    fn the_wow_link_rule_keeps_the_hook_in_and_makes_the_field_a_chat_box() {
        let d = defaults();
        let wow = id("World of Warcraft", "Wow.exe", "GxWindowClass", "World of Warcraft");
        let mut rules = vec![Rule::exe("notepad.exe", Mode::Off, RuleKind::User)];
        // the default: off, the hook comes out
        let r = resolve(&rules, &d, &wow);
        assert!(r.unhook() && !r.mode.via_link());
        set_wow_link(&mut rules, true);
        assert!(wow_link_on(&rules));
        assert_eq!(rules.len(), 1 + WOW_EXES.len());
        assert_eq!(rules[0].exe.as_deref(), Some("Wow.exe"), "the game exes go in front, in order");
        let r = resolve(&rules, &d, &wow);
        assert_eq!((r.mode, r.kind, r.field), (Mode::Link, RuleKind::Game, FieldKind::Chat));
        assert!(!r.unhook(), "the link keeps the hook in");
        assert_eq!(r.user_rule, Some(0));
        let classic = resolve(&rules, &d, &id("World of Warcraft", "WOWCLASSIC.EXE", "GxWindowClass", ""));
        assert_eq!(classic.mode, Mode::Link, "every game exe, case-insensitively");
        // twice on adds nothing twice; off removes only the link rules
        set_wow_link(&mut rules, true);
        assert_eq!(rules.len(), 1 + WOW_EXES.len());
        set_wow_link(&mut rules, false);
        assert_eq!(rules, vec![Rule::exe("notepad.exe", Mode::Off, RuleKind::User)]);
        assert!(resolve(&rules, &d, &wow).unhook(), "back to the default");
        // a plain Off rule for Wow.exe is not a link rule
        rules.push(Rule::exe("Wow.exe", Mode::Off, RuleKind::User));
        assert!(!wow_link_on(&rules));
        set_wow_link(&mut rules, true);
        assert!(rules.iter().any(|r| r.exe.as_deref() == Some("Wow.exe") && r.mode == Mode::Off), "the user's own rule stays (the link rules come first)");
        assert_eq!(resolve(&rules, &d, &wow).mode, Mode::Link);
    }
}
