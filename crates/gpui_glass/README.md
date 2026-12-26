# gpui_glass

Liquid glass for [GPUI](https://github.com/zed-industries/gpui) apps on Windows and Linux. All of it is in this crate
and in `gpui::Glass`, which it re-exports. It was made for [Breve](https://github.com/squidys-tools/breve), and this
fork of GPUI is where it is kept up to date.

There are two kinds, and they work together:

- **`Glass`** is an element. It bends what the window has already drawn under it, so it suits a switch's knob, a
  highlight that glides over a list, or a magnifier. It takes a rounded rectangle or any outline.
- **`DesktopGlass`** is the glass behind a whole window. It bends and blurs what is on the desktop there, in a rounded
  shape or in separate petals, as a radial menu has them.

## Using it

Every GPUI crate has to come from the same commit, so patch them together with `gpui_glass`:

```toml
[dependencies]
gpui = "0.3.0"
gpui_platform = { version = "0.3.0", features = ["wayland", "x11"] }
gpui_glass = { git = "https://github.com/squidys-tools/gpui", rev = "<commit>" }

[patch.crates-io]
gpui = { git = "https://github.com/squidys-tools/gpui", rev = "<commit>" }
gpui_platform = { git = "https://github.com/squidys-tools/gpui", rev = "<commit>" }
```

The newest commit is the head of the `breve` branch. Pin a commit and not the branch, which is rebased when GPUI is
updated.

A drop of glass over a window's own content is one child, laid after what it bends:

```rust
div().relative().size(px(76.0)).child(Glass::default().magnify(1.4))
```

Glass behind a window is made as the window opens, then shaped from a task each time the window moves or changes size:

```rust
let glass = DesktopGlass::new(window, Kind::Live, place, cx)?.with_panel_lens(reach, false, cx);
glass.shape().set(origin, size, scale, outline, Bar::default(), true);
```

The window needs `WindowBackgroundAppearance::Transparent`, and paints its own tint over the glass. `set_blur` chooses
between clear and frosted glass for the whole app. [`examples/panel.rs`](examples/panel.rs) has both kinds in one
window:

```sh
cargo run -p gpui_glass --example panel
```

## Where it works

| | `Glass` | `DesktopGlass` |
|---|---|---|
| Windows 11 | yes | yes, and it can follow what moves behind it |
| Windows 10 | yes | no, `DesktopGlass::new` fails |
| Sway, Hyprland, COSMIC, KDE | yes | yes, from one reading of the screen as the window opens; or the compositor's own live blur where it has one |
| GNOME, X11 | yes | no, `is_bare` says so and the window should draw a denser tint |
| macOS | draws nothing | the crate is empty |

On KDE, KWin lets an app read the screen only when its installed `.desktop` file has
`X-KDE-DBUS-Restricted-Interfaces=org.kde.KWin.ScreenShot2`.

## License

This crate is MIT. GPUI is Apache-2.0. Bending inward from the edge is
[gpui-vitra](https://github.com/kannagi0303/gpui-vitra)'s idea (MIT).
