//! Minimal US XKB keymap and GPUI-to-evdev key translation for the embedded Wayland seat.
//!
//! `foot` compiles the keymap sent via `wl_keyboard::keymap` with `libxkbcommon`.
use gpui::Keystroke;

/// XKB modifier masks matching the `xkb_types` / `xkb_symbols` definition below.
pub const MOD_SHIFT: u32 = 1 << 0;
pub const MOD_LOCK: u32 = 1 << 1;
pub const MOD_CTRL: u32 = 1 << 2;
pub const MOD_ALT: u32 = 1 << 3;
pub const MOD_SUPER: u32 = 1 << 6;

/// Complete self-contained XKB keymap text (evdev keycodes = Linux keycode + 8) with a
/// standard US layout, navigation keys, F1-F12, and Shift/Ctrl/Alt/Super modifiers.
pub const US_KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "evdev" {
    minimum = 8;
    maximum = 255;
    <ESC> = 9;
    <AE01> = 10; <AE02> = 11; <AE03> = 12; <AE04> = 13; <AE05> = 14;
    <AE06> = 15; <AE07> = 16; <AE08> = 17; <AE09> = 18; <AE10> = 19;
    <AE11> = 20; <AE12> = 21; <BKSP> = 22; <TAB> = 23;
    <AD01> = 24; <AD02> = 25; <AD03> = 26; <AD04> = 27; <AD05> = 28;
    <AD06> = 29; <AD07> = 30; <AD08> = 31; <AD09> = 32; <AD10> = 33;
    <AD11> = 34; <AD12> = 35; <RTRN> = 36; <LCTL> = 37;
    <AC01> = 38; <AC02> = 39; <AC03> = 40; <AC04> = 41; <AC05> = 42;
    <AC06> = 43; <AC07> = 44; <AC08> = 45; <AC09> = 46; <AC10> = 47;
    <AC11> = 48; <TLDE> = 49; <LFSH> = 50; <BKSL> = 51;
    <AB01> = 52; <AB02> = 53; <AB03> = 54; <AB04> = 55; <AB05> = 56;
    <AB06> = 57; <AB07> = 58; <AB08> = 59; <AB09> = 60; <AB10> = 61;
    <RTSH> = 62; <LALT> = 64; <SPCE> = 65; <CAPS> = 66;
    <FK01> = 67; <FK02> = 68; <FK03> = 69; <FK04> = 70; <FK05> = 71; <FK06> = 72;
    <FK07> = 73; <FK08> = 74; <FK09> = 75; <FK10> = 76; <FK11> = 95; <FK12> = 96;
    <RCTL> = 105; <RALT> = 108; <HOME> = 110; <UP> = 111; <PGUP> = 112;
    <LEFT> = 113; <RGHT> = 114; <END> = 115; <DOWN> = 116; <PGDN> = 117;
    <INS> = 118; <DELE> = 119; <LWIN> = 133; <RWIN> = 134;
};

xkb_types "minimal" {
    virtual_modifiers Alt, Super;
    type "ONE_LEVEL" {
        modifiers = none;
        level_name[Level1] = "Any";
    };
    type "TWO_LEVEL" {
        modifiers = Shift;
        map[Shift] = Level2;
        level_name[Level1] = "Base";
        level_name[Level2] = "Shift";
    };
    type "ALPHABETIC" {
        modifiers = Shift + Lock;
        map[Shift] = Level2;
        map[Lock] = Level2;
        level_name[Level1] = "Base";
        level_name[Level2] = "Caps";
    };
};

xkb_compatibility "minimal" {
    virtual_modifiers Alt, Super;
    interpret Shift_L+AnyOf(all) { action = SetMods(modifiers=Shift); };
    interpret Shift_R+AnyOf(all) { action = SetMods(modifiers=Shift); };
    interpret Control_L+AnyOf(all) { action = SetMods(modifiers=Control); };
    interpret Control_R+AnyOf(all) { action = SetMods(modifiers=Control); };
    interpret Alt_L+AnyOf(all) { action = SetMods(modifiers=Alt); };
    interpret Alt_R+AnyOf(all) { action = SetMods(modifiers=Alt); };
    interpret Super_L+AnyOf(all) { action = SetMods(modifiers=Super); };
    interpret Super_R+AnyOf(all) { action = SetMods(modifiers=Super); };
    interpret Caps_Lock+AnyOf(all) { action = LockMods(modifiers=Lock); };
};

xkb_symbols "us" {
    name[Group1] = "English (US)";
    key <ESC>  { [ Escape ] };
    key <AE01> { [ 1, exclam ] };
    key <AE02> { [ 2, at ] };
    key <AE03> { [ 3, numbersign ] };
    key <AE04> { [ 4, dollar ] };
    key <AE05> { [ 5, percent ] };
    key <AE06> { [ 6, asciicircum ] };
    key <AE07> { [ 7, ampersand ] };
    key <AE08> { [ 8, asterisk ] };
    key <AE09> { [ 9, parenleft ] };
    key <AE10> { [ 0, parenright ] };
    key <AE11> { [ minus, underscore ] };
    key <AE12> { [ equal, plus ] };
    key <BKSP> { [ BackSpace ] };
    key <TAB>  { [ Tab, ISO_Left_Tab ] };
    key <AD01> { type="ALPHABETIC", [ q, Q ] };
    key <AD02> { type="ALPHABETIC", [ w, W ] };
    key <AD03> { type="ALPHABETIC", [ e, E ] };
    key <AD04> { type="ALPHABETIC", [ r, R ] };
    key <AD05> { type="ALPHABETIC", [ t, T ] };
    key <AD06> { type="ALPHABETIC", [ y, Y ] };
    key <AD07> { type="ALPHABETIC", [ u, U ] };
    key <AD08> { type="ALPHABETIC", [ i, I ] };
    key <AD09> { type="ALPHABETIC", [ o, O ] };
    key <AD10> { type="ALPHABETIC", [ p, P ] };
    key <AD11> { [ bracketleft, braceleft ] };
    key <AD12> { [ bracketright, braceright ] };
    key <RTRN> { [ Return ] };
    key <LCTL> { [ Control_L ] };
    key <AC01> { type="ALPHABETIC", [ a, A ] };
    key <AC02> { type="ALPHABETIC", [ s, S ] };
    key <AC03> { type="ALPHABETIC", [ d, D ] };
    key <AC04> { type="ALPHABETIC", [ f, F ] };
    key <AC05> { type="ALPHABETIC", [ g, G ] };
    key <AC06> { type="ALPHABETIC", [ h, H ] };
    key <AC07> { type="ALPHABETIC", [ j, J ] };
    key <AC08> { type="ALPHABETIC", [ k, K ] };
    key <AC09> { type="ALPHABETIC", [ l, L ] };
    key <AC10> { [ semicolon, colon ] };
    key <AC11> { [ apostrophe, quotedbl ] };
    key <TLDE> { [ grave, asciitilde ] };
    key <LFSH> { [ Shift_L ] };
    key <BKSL> { [ backslash, bar ] };
    key <AB01> { type="ALPHABETIC", [ z, Z ] };
    key <AB02> { type="ALPHABETIC", [ x, X ] };
    key <AB03> { type="ALPHABETIC", [ c, C ] };
    key <AB04> { type="ALPHABETIC", [ v, V ] };
    key <AB05> { type="ALPHABETIC", [ b, B ] };
    key <AB06> { type="ALPHABETIC", [ n, N ] };
    key <AB07> { type="ALPHABETIC", [ m, M ] };
    key <AB08> { [ comma, less ] };
    key <AB09> { [ period, greater ] };
    key <AB10> { [ slash, question ] };
    key <RTSH> { [ Shift_R ] };
    key <LALT> { [ Alt_L ] };
    key <SPCE> { [ space ] };
    key <CAPS> { [ Caps_Lock ] };
    key <FK01> { [ F1 ] };
    key <FK02> { [ F2 ] };
    key <FK03> { [ F3 ] };
    key <FK04> { [ F4 ] };
    key <FK05> { [ F5 ] };
    key <FK06> { [ F6 ] };
    key <FK07> { [ F7 ] };
    key <FK08> { [ F8 ] };
    key <FK09> { [ F9 ] };
    key <FK10> { [ F10 ] };
    key <FK11> { [ F11 ] };
    key <FK12> { [ F12 ] };
    key <RCTL> { [ Control_R ] };
    key <RALT> { [ Alt_R ] };
    key <HOME> { [ Home ] };
    key <UP>   { [ Up ] };
    key <PGUP> { [ Prior ] };
    key <LEFT> { [ Left ] };
    key <RGHT> { [ Right ] };
    key <END>  { [ End ] };
    key <DOWN> { [ Down ] };
    key <PGDN> { [ Next ] };
    key <INS>  { [ Insert ] };
    key <DELE> { [ Delete ] };
    key <LWIN> { [ Super_L ] };
    key <RWIN> { [ Super_R ] };
    modifier_map Shift { <LFSH>, <RTSH> };
    modifier_map Lock { <CAPS> };
    modifier_map Control { <LCTL>, <RCTL> };
    modifier_map Mod1 { <LALT>, <RALT> };
    modifier_map Mod4 { <LWIN>, <RWIN> };
};
};
"#;

/// Map a GPUI `Keystroke` to a Linux evdev keycode (without the +8 XKB offset) and XKB
/// modifier bitmask. Returns `None` for keys without a mapping in `US_KEYMAP`.
pub fn evdev_key(stroke: &Keystroke) -> Option<(u32, u32)> {
    let mut mods = 0u32;
    if stroke.modifiers.shift {
        mods |= MOD_SHIFT;
    }
    if stroke.modifiers.control {
        mods |= MOD_CTRL;
    }
    if stroke.modifiers.alt {
        mods |= MOD_ALT;
    }
    if stroke.modifiers.platform {
        mods |= MOD_SUPER;
    }
    let key = stroke.key.as_str();
    let (code, shifted) = match key {
        "escape" => (1, false),
        "1" => (2, false),
        "!" => (2, true),
        "2" => (3, false),
        "@" => (3, true),
        "3" => (4, false),
        "#" => (4, true),
        "4" => (5, false),
        "$" => (5, true),
        "5" => (6, false),
        "%" => (6, true),
        "6" => (7, false),
        "^" => (7, true),
        "7" => (8, false),
        "&" => (8, true),
        "8" => (9, false),
        "*" => (9, true),
        "9" => (10, false),
        "(" => (10, true),
        "0" => (11, false),
        ")" => (11, true),
        "-" => (12, false),
        "_" => (12, true),
        "=" => (13, false),
        "+" => (13, true),
        "backspace" => (14, false),
        "tab" => (15, false),
        "q" => (16, false),
        "w" => (17, false),
        "e" => (18, false),
        "r" => (19, false),
        "t" => (20, false),
        "y" => (21, false),
        "u" => (22, false),
        "i" => (23, false),
        "o" => (24, false),
        "p" => (25, false),
        "[" => (26, false),
        "{" => (26, true),
        "]" => (27, false),
        "}" => (27, true),
        "enter" => (28, false),
        "a" => (30, false),
        "s" => (31, false),
        "d" => (32, false),
        "f" => (33, false),
        "g" => (34, false),
        "h" => (35, false),
        "j" => (36, false),
        "k" => (37, false),
        "l" => (38, false),
        ";" => (39, false),
        ":" => (39, true),
        "'" => (40, false),
        "\"" => (40, true),
        "`" => (41, false),
        "~" => (41, true),
        "\\" => (43, false),
        "|" => (43, true),
        "z" => (44, false),
        "x" => (45, false),
        "c" => (46, false),
        "v" => (47, false),
        "b" => (48, false),
        "n" => (49, false),
        "m" => (50, false),
        "," => (51, false),
        "<" => (51, true),
        "." => (52, false),
        ">" => (52, true),
        "/" => (53, false),
        "?" => (53, true),
        "space" | " " => (57, false),
        "f1" => (59, false),
        "f2" => (60, false),
        "f3" => (61, false),
        "f4" => (62, false),
        "f5" => (63, false),
        "f6" => (64, false),
        "f7" => (65, false),
        "f8" => (66, false),
        "f9" => (67, false),
        "f10" => (68, false),
        "f11" => (87, false),
        "f12" => (88, false),
        "home" => (102, false),
        "up" => (103, false),
        "pageup" => (104, false),
        "left" => (105, false),
        "right" => (106, false),
        "end" => (107, false),
        "down" => (108, false),
        "pagedown" => (109, false),
        "insert" => (110, false),
        "delete" => (111, false),
        _ => return None,
    };
    if shifted {
        mods |= MOD_SHIFT;
    }
    Some((code, mods))
}
